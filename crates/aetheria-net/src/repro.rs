//! `*.netrepro.json` bundle schema, serialization, and deterministic replay verifier.

use std::collections::BTreeMap;

use aetheria_ecs::canonicalize_json;
use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InputFrame, ReplayInputEntry, SimRunner};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};

use crate::config::{FaultProfile, NetReproRollbackConfig};
use crate::error::NetError;
use crate::session::{RollbackEvent, RollbackSession};
use crate::transport::{SimFaultMesh, SimFaultTransport};

/// Current `*.netrepro.json` format version (`docs/specs/horizons-4-to-7-execution-spec.md` §2.6).
pub const NETREPRO_FORMAT_VERSION: u16 = 1;

/// Deterministic minimal reproduction bundle for a rollback desync or stall
/// (`docs/specs/horizons-4-to-7-execution-spec.md` §2.6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetReproBundle {
    /// Format schema version (always `1`).
    pub format_version: u16,
    /// Deterministic seed driving the fault-injection mesh (and session metadata).
    pub seed: u64,
    /// Lowercase 64-char hex `BLAKE3` digest of the compiled project specification.
    pub spec_hash: String,
    /// Number of peers in the session (`2..=4`).
    pub num_players: u8,
    /// Rollback timing configuration block.
    pub rollback_config: NetReproRollbackConfig,
    /// Fault-injection parameters active during the failure.
    pub fault_profile: FaultProfile,
    /// Tick at which the state hash mismatch was detected.
    pub mismatch_tick: u64,
    /// Flat sparse input entries sorted by `(tick, player_id)`.
    pub inputs: Vec<ReplayInputEntry>,
    /// Local peer's `BLAKE3` hex state hash at `mismatch_tick`.
    pub local_hash: String,
    /// Remote peer's `BLAKE3` hex state hash at `mismatch_tick`.
    pub remote_hash: String,
}

impl NetReproBundle {
    /// Validates format version, config bounds, and hash fields.
    pub fn validate(&self) -> Result<(), NetError> {
        if self.format_version != NETREPRO_FORMAT_VERSION {
            return Err(NetError::UnsupportedVersion {
                actual: self.format_version,
                expected: NETREPRO_FORMAT_VERSION,
            });
        }
        self.fault_profile.validate()?;
        self.rollback_config
            .to_rollback_config(self.num_players, 0)
            .validate()?;
        if !self.local_hash.is_empty() {
            let _ = StateHash::from_hex(&self.local_hash)
                .map_err(|e| NetError::Repro(format!("invalid local_hash: {e}")))?;
        }
        if !self.remote_hash.is_empty() {
            let _ = StateHash::from_hex(&self.remote_hash)
                .map_err(|e| NetError::Repro(format!("invalid remote_hash: {e}")))?;
        }
        Ok(())
    }

    /// Serializes this bundle to canonical key-sorted pretty JSON.
    pub fn to_canonical_json(&self) -> Result<String, NetError> {
        let value = serde_json::to_value(self).map_err(|e| NetError::Repro(e.to_string()))?;
        let canonical = canonicalize_json(&value);
        serde_json::to_string_pretty(&canonical).map_err(|e| NetError::Repro(e.to_string()))
    }

    /// Deserializes and validates a `*.netrepro.json` bundle from JSON text.
    pub fn from_json(text: &str) -> Result<Self, NetError> {
        let bundle: Self =
            serde_json::from_str(text).map_err(|e| NetError::Repro(e.to_string()))?;
        bundle.validate()?;
        Ok(bundle)
    }

    /// Generates the JSON Schema (2020-12 via `schemars` 1.0) for `*.netrepro.json`.
    pub fn json_schema_json() -> Result<String, NetError> {
        let schema = schema_for!(Self);
        serde_json::to_string_pretty(&schema).map_err(|e| NetError::Repro(e.to_string()))
    }

    /// Builds a tick-indexed lookup table of input frames per player.
    #[must_use]
    pub fn input_table(&self) -> BTreeMap<Tick, BTreeMap<u8, InputFrame>> {
        let mut table: BTreeMap<Tick, BTreeMap<u8, InputFrame>> = BTreeMap::new();
        for entry in &self.inputs {
            table
                .entry(Tick::new(entry.tick))
                .or_default()
                .insert(entry.player_id, entry.to_frame());
        }
        table
    }
}

/// Outcome of replaying a [`NetReproBundle`] through [`verify_net_repro`].
#[derive(Clone, Debug, PartialEq)]
pub struct NetReproVerifyReport {
    /// `true` if a `DesyncDetected` event occurred at `bundle.mismatch_tick`
    /// matching the bundle's `(local_hash, remote_hash)` pair (in either peer orientation).
    pub reproduced_exact_mismatch: bool,
    /// `true` if any desync was observed during replay.
    pub any_desync_detected: bool,
    /// First tick where a desync was observed, if any.
    pub first_desync_tick: Option<u64>,
    /// Observed local hash at the first desync tick, if any.
    pub observed_local_hash: Option<StateHash>,
    /// Observed remote hash at the first desync tick, if any.
    pub observed_remote_hash: Option<StateHash>,
    /// Confirmed state hashes at `bundle.mismatch_tick` keyed by `player_id`, if reached.
    pub peer_hashes_at_mismatch_tick: BTreeMap<u8, StateHash>,
    /// All rollback events collected across peers during replay.
    pub events: Vec<(u8, RollbackEvent)>,
}

/// Replays a [`NetReproBundle`] offline across a deterministic [`SimFaultMesh`].
///
/// The caller supplies `make_sim(player_id)` to instantiate each peer's [`SimRunner`].
/// Passing clean identical runners verifies whether a previously recorded desync is fixed;
/// passing the original faulty runner reproduces the exact mismatch.
pub fn verify_net_repro<B, F>(
    bundle: &NetReproBundle,
    mut make_sim: F,
) -> Result<NetReproVerifyReport, NetError>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    bundle.validate()?;
    let mesh = SimFaultMesh::new(bundle.num_players, bundle.seed, bundle.fault_profile)?;
    let inputs = bundle.input_table();

    let mut sessions: Vec<RollbackSession<B, SimFaultTransport>> = Vec::new();
    for player_id in 0..bundle.num_players {
        let cfg = bundle
            .rollback_config
            .to_rollback_config(bundle.num_players, player_id);
        let transport = mesh.create_transport(player_id)?;
        let session = RollbackSession::new(make_sim(player_id), transport, cfg)?
            .with_seed(bundle.seed)
            .with_spec_hash(bundle.spec_hash.clone())
            .with_fault_profile(bundle.fault_profile);
        sessions.push(session);
    }

    let expected_local = if bundle.local_hash.is_empty() {
        None
    } else {
        Some(
            StateHash::from_hex(&bundle.local_hash)
                .map_err(|e| NetError::Repro(format!("invalid local_hash: {e}")))?,
        )
    };
    let expected_remote = if bundle.remote_hash.is_empty() {
        None
    } else {
        Some(
            StateHash::from_hex(&bundle.remote_hash)
                .map_err(|e| NetError::Repro(format!("invalid remote_hash: {e}")))?,
        )
    };

    let target_tick = Tick::new(bundle.mismatch_tick);
    let max_steps = bundle
        .mismatch_tick
        .saturating_add(u64::from(bundle.rollback_config.input_delay_ticks))
        .saturating_add(120);

    let mut report = NetReproVerifyReport {
        reproduced_exact_mismatch: false,
        any_desync_detected: false,
        first_desync_tick: None,
        observed_local_hash: None,
        observed_remote_hash: None,
        peer_hashes_at_mismatch_tick: BTreeMap::new(),
        events: Vec::new(),
    };

    for _ in 0..max_steps {
        let mut all_past_target = true;
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            let input_tick = session
                .tick()
                .saturating_add(u64::from(bundle.rollback_config.input_delay_ticks));
            let frame = inputs
                .get(&input_tick)
                .and_then(|m| m.get(&pid))
                .copied()
                .unwrap_or_else(|| InputFrame::neutral(pid));
            let evs = session.advance_tick(frame)?;
            for ev in evs {
                if let RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    ..
                } = &ev
                {
                    report.any_desync_detected = true;
                    if report.first_desync_tick.is_none() {
                        report.first_desync_tick = Some(*tick);
                        report.observed_local_hash = Some(*local_hash);
                        report.observed_remote_hash = Some(*remote_hash);
                    }
                    if *tick == bundle.mismatch_tick
                        && let (Some(el), Some(er)) = (expected_local, expected_remote)
                        && ((*local_hash == el && *remote_hash == er)
                            || (*local_hash == er && *remote_hash == el))
                    {
                        report.reproduced_exact_mismatch = true;
                    }
                }
                report.events.push((pid, ev));
            }
            if session.confirmed_state_tick() < target_tick {
                all_past_target = false;
            }
            if let Some(h) = session.hash_at(target_tick) {
                report.peer_hashes_at_mismatch_tick.insert(pid, h);
            }
        }
        mesh.advance_tick();

        if all_past_target && report.any_desync_detected {
            break;
        }
    }

    // Drain any in-flight checksum packets.
    for _ in 0..40 {
        mesh.advance_tick();
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            let evs = session.poll_network()?;
            for ev in evs {
                if let RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    ..
                } = &ev
                {
                    report.any_desync_detected = true;
                    if report.first_desync_tick.is_none() {
                        report.first_desync_tick = Some(*tick);
                        report.observed_local_hash = Some(*local_hash);
                        report.observed_remote_hash = Some(*remote_hash);
                    }
                    if *tick == bundle.mismatch_tick
                        && let (Some(el), Some(er)) = (expected_local, expected_remote)
                        && ((*local_hash == el && *remote_hash == er)
                            || (*local_hash == er && *remote_hash == el))
                    {
                        report.reproduced_exact_mismatch = true;
                    }
                }
                report.events.push((pid, ev));
            }
            if let Some(h) = session.hash_at(target_tick) {
                report.peer_hashes_at_mismatch_tick.insert(pid, h);
            }
        }
        if report.reproduced_exact_mismatch {
            break;
        }
    }

    Ok(report)
}
