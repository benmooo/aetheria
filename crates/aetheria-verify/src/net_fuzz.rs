//! Multi-peer deterministic rollback network fuzzing and `ddmin` minimization
//! emitting replayable `*.netrepro.json` bundles (ADR-0012 §3).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use aetheria_ecs::{DiffMode, EntityId, ModifiedEntry, WorldDiff};
use aetheria_math::{StateHash, StateHasher, Tick};
use aetheria_net::{
    FaultProfile, MAX_PLAYERS, MIN_PLAYERS, NETREPRO_FORMAT_VERSION, NetReproBundle,
    NetReproRollbackConfig, RollbackConfig, RollbackEvent, RollbackSession, SimFaultMesh,
    SimFaultStats, SimFaultTransport, verify_net_repro,
};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, InputFrame, PresentationCue, ReplayInputEntry, RewindReport,
    RunReport, RunRequest, SimError, SimRunner, StepReport,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::VerifyError;

/// Domain-separation tag for deterministic network fuzzer input streams.
pub const NET_FUZZ_INPUT_DOMAIN: &[u8] = b"aetheria:net_fuzz:input:v1";

/// Default combined peer-tick budget for `verify.net_fuzz` (ADR-0012 §6).
pub const DEFAULT_NET_FUZZ_PEER_TICKS: u64 = 50_000;

/// Default replay evaluation budget for `ddmin` minimization.
pub const DEFAULT_NET_FUZZ_MINIMIZE_ATTEMPTS: usize = 128;

/// Default placeholder spec hash when running standalone synthetic `FuzzSim`.
pub const DEFAULT_FUZZ_SPEC_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Named adversarial network fault presets for rollback fuzzing (ADR-0012 §3).
#[derive(
    Copy, Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum NetFuzzPreset {
    /// Clean LAN (`4 ms` RTT, `±1 ms` jitter, `0%` loss/reorder/duplicate).
    LanClean,
    /// Broadband jitter (`60 ms` RTT, `±12 ms` jitter, `1%` loss, `0.5%` reorder, `0.5%` duplicate).
    BroadbandJitter,
    /// Adversarial mobile (`150 ms` RTT, `±30 ms` jitter, `5%` loss, `2%` reorder, `1%` duplicate).
    #[default]
    MobilePoor,
}

impl NetFuzzPreset {
    /// Returns the canonical snake_case preset identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LanClean => "lan_clean",
            Self::BroadbandJitter => "broadband_jitter",
            Self::MobilePoor => "mobile_poor",
        }
    }

    /// Returns the [`FaultProfile`] corresponding to this preset.
    #[must_use]
    pub const fn fault_profile(self) -> FaultProfile {
        match self {
            Self::LanClean => FaultProfile::lan_clean(),
            Self::BroadbandJitter => FaultProfile::broadband_jitter(),
            Self::MobilePoor => FaultProfile::mobile_poor(),
        }
    }

    /// Parses a preset name (`lan_clean`, `broadband_jitter`, `mobile_poor`).
    pub fn parse(raw: &str) -> Result<Self, VerifyError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lan_clean" => Ok(Self::LanClean),
            "broadband_jitter" => Ok(Self::BroadbandJitter),
            "mobile_poor" => Ok(Self::MobilePoor),
            other => Err(VerifyError::InvalidArgs(format!(
                "unknown net_fuzz preset '{other}' (expected lan_clean, broadband_jitter, or mobile_poor)"
            ))),
        }
    }
}

impl fmt::Display for NetFuzzPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Optional deterministic 1-bit state divergence injection for negative testing.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DesyncInjection {
    /// Peer index on which to flip a single authoritative state bit.
    pub target_player_id: u8,
    /// Post-step simulation tick (`1`-based) at which to flip the bit.
    pub at_tick: u64,
    /// Bit index (`0..64`) flipped inside `fault_bit`.
    pub bit_index: u8,
}

impl DesyncInjection {
    /// Creates a 1-bit state divergence injector on bit 0 of `target_player_id` at `at_tick`.
    #[must_use]
    pub const fn one_bit(target_player_id: u8, at_tick: u64) -> Self {
        Self {
            target_player_id,
            at_tick,
            bit_index: 0,
        }
    }
}

/// Configuration for multi-peer [`SimFaultMesh`] + [`RollbackSession`] fuzzing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetFuzzConfig {
    /// Number of participating peers (`2..=4`).
    pub num_players: u8,
    /// Deterministic seed driving both fault injection and input generation.
    pub seed: u64,
    /// Target combined peer-ticks across all peers (`ticks_per_peer = ceil(peer_ticks / num_players)`).
    pub peer_ticks: u64,
    /// Named adversarial network preset.
    pub preset: NetFuzzPreset,
    /// Optional explicit fault profile overriding `preset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault_profile_override: Option<FaultProfile>,
    /// Rollback window, input delay, and checksum interval settings.
    #[serde(default)]
    pub rollback_config: NetReproRollbackConfig,
    /// Pause simulation advancement when a remote peer lags past this many ticks.
    #[serde(default = "default_max_prediction_stall_ticks")]
    pub max_prediction_stall_ticks: u32,
    /// Number of trailing frames resent per redundant input packet.
    #[serde(default = "default_input_redundancy_frames")]
    pub input_redundancy_frames: u8,
    /// Maximum replay evaluations used by `ddmin` when minimizing a failure.
    #[serde(default = "default_max_minimize_attempts")]
    pub max_minimize_attempts: usize,
    /// Lowercase 64-char hex `BLAKE3` spec hash recorded into emitted `*.netrepro.json` bundles.
    #[serde(default = "default_spec_hash")]
    pub spec_hash: String,
}

const fn default_max_prediction_stall_ticks() -> u32 {
    12
}

const fn default_input_redundancy_frames() -> u8 {
    4
}

const fn default_max_minimize_attempts() -> usize {
    DEFAULT_NET_FUZZ_MINIMIZE_ATTEMPTS
}

fn default_spec_hash() -> String {
    DEFAULT_FUZZ_SPEC_HASH.to_string()
}

impl Default for NetFuzzConfig {
    fn default() -> Self {
        Self {
            num_players: 2,
            seed: 0xA37E_121A_0007,
            peer_ticks: DEFAULT_NET_FUZZ_PEER_TICKS,
            preset: NetFuzzPreset::MobilePoor,
            fault_profile_override: None,
            rollback_config: NetReproRollbackConfig::default(),
            max_prediction_stall_ticks: default_max_prediction_stall_ticks(),
            input_redundancy_frames: default_input_redundancy_frames(),
            max_minimize_attempts: default_max_minimize_attempts(),
            spec_hash: default_spec_hash(),
        }
    }
}

impl NetFuzzConfig {
    /// Returns the effective canonicalized [`FaultProfile`].
    #[must_use]
    pub fn effective_fault_profile(&self) -> FaultProfile {
        self.fault_profile_override
            .unwrap_or_else(|| self.preset.fault_profile())
            .canonicalized()
    }

    /// Returns the per-peer target tick count guaranteeing `>= self.peer_ticks` combined peer-ticks.
    #[must_use]
    pub fn ticks_per_peer(&self) -> u64 {
        let players = u64::from(self.num_players.max(1));
        self.peer_ticks.div_ceil(players).max(1)
    }

    /// Builds a peer-local [`RollbackConfig`] from this fuzz configuration.
    #[must_use]
    pub fn rollback_config_for_peer(&self, local_player_id: u8) -> RollbackConfig {
        RollbackConfig {
            num_players: self.num_players,
            local_player_id,
            max_rollback_ticks: self.rollback_config.max_rollback_ticks,
            input_delay_ticks: self.rollback_config.input_delay_ticks,
            input_redundancy_frames: self.input_redundancy_frames,
            sync_check_interval_ticks: self.rollback_config.sync_check_interval_ticks,
            max_prediction_stall_ticks: self.max_prediction_stall_ticks,
        }
    }

    /// Validates player bounds, tick budget, fault probabilities, and rollback settings.
    pub fn validate(&self) -> Result<(), VerifyError> {
        if !(MIN_PLAYERS..=MAX_PLAYERS).contains(&self.num_players) {
            return Err(VerifyError::InvalidArgs(format!(
                "num_players must be in {MIN_PLAYERS}..={MAX_PLAYERS}, got {}",
                self.num_players
            )));
        }
        if self.peer_ticks == 0 {
            return Err(VerifyError::InvalidArgs(
                "peer_ticks must be >= 1".to_string(),
            ));
        }
        self.effective_fault_profile()
            .validate()
            .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
        self.rollback_config_for_peer(0)
            .validate()
            .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
        if self.max_minimize_attempts == 0 {
            return Err(VerifyError::InvalidArgs(
                "max_minimize_attempts must be >= 1".to_string(),
            ));
        }
        Ok(())
    }
}

/// Classification of a failure caught during rollback fuzzing.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetFuzzFailureKind {
    /// A `RollbackEvent::DesyncDetected` checksum mismatch fired across peers.
    ChecksumMismatch,
    /// Two peers disagreed on the retained `BLAKE3` state hash for the same confirmed tick.
    ConfirmedHashMismatch,
    /// Peers failed to advance to the target confirmed tick within the bounded step limit.
    StallTimeout,
}

/// Recorded divergence or stall failure plus its `ddmin`-minimized `*.netrepro.json` bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetFuzzDesync {
    /// Failure category.
    pub kind: NetFuzzFailureKind,
    /// Peer that first observed the mismatch or lagged behind.
    pub peer_id: u8,
    /// Confirmed simulation tick of the mismatch (or frontier tick on stall).
    pub tick: u64,
    /// Local peer's lowercase 64-char hex `BLAKE3` state hash at `tick` (empty on stall).
    pub local_hash: String,
    /// Remote peer's lowercase 64-char hex `BLAKE3` state hash at `tick` (empty on stall).
    pub remote_hash: String,
    /// Original unminimized sparse input entry count.
    pub original_inputs: usize,
    /// Minimized sparse input entry count persisted in `repro_bundle`.
    pub minimized_inputs: usize,
    /// Original fault profile before minimization.
    pub original_fault_profile: FaultProfile,
    /// Minimized fault profile persisted in `repro_bundle`.
    pub minimized_fault_profile: FaultProfile,
    /// Total replay evaluations consumed by `ddmin` minimization.
    pub minimization_attempts: usize,
    /// Whether `repro_bundle` was verified to reproduce the failure deterministically offline.
    pub repro_verified: bool,
    /// Number of entries in `RollbackSession::last_desync_diff()`, if available.
    pub world_diff_entries: usize,
    /// Minimized, self-contained, replayable `*.netrepro.json` bundle.
    pub repro_bundle: NetReproBundle,
}

/// Aggregate result emitted by [`run_net_fuzz`] and `verify.net_fuzz`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetFuzzReport {
    /// `true` iff zero desyncs/stalls occurred and all confirmed peer hashes matched byte-for-byte.
    pub passed: bool,
    /// Fault preset selected in the fuzz config.
    pub preset: NetFuzzPreset,
    /// Effective fault profile executed.
    pub fault_profile: FaultProfile,
    /// Deterministic seed used for fault injection and input generation.
    pub seed: u64,
    /// Number of simulated peers (`2..=4`).
    pub num_players: u8,
    /// Requested combined peer-tick budget.
    pub target_peer_ticks: u64,
    /// Actual combined confirmed peer-ticks executed (`sum_p confirmed_tick_p`).
    pub peer_ticks: u64,
    /// Per-peer target ticks (`ceil(target_peer_ticks / num_players)`).
    pub ticks_per_peer: u64,
    /// Total confirmed ticks checked across every peer byte-for-byte.
    pub confirmed_ticks_checked: u64,
    /// Highest confirmed tick shared by all peers at termination.
    pub final_confirmed_tick: u64,
    /// Per-peer lowercase 64-char hex `BLAKE3` state hash at `final_confirmed_tick`.
    pub final_confirmed_hashes: BTreeMap<u8, String>,
    /// `true` iff every peer present in `final_confirmed_hashes` matches byte-for-byte.
    pub all_confirmed_hashes_equal: bool,
    /// Cumulative rollback operations executed across all peers.
    pub total_rollbacks: u64,
    /// Deepest single rollback observed on any peer.
    pub max_rollback_depth: u32,
    /// Cumulative ticks resimulated during rollback replays.
    pub total_ticks_replayed: u64,
    /// Cumulative rollbacks exceeding `max_rollback_ticks`.
    pub over_budget_rollbacks: u64,
    /// Cumulative `ChecksumOk` events observed across all peers.
    pub checksums_ok: u64,
    /// Cumulative `PeerStalled` events observed across all peers.
    pub stall_events: u64,
    /// Cumulative simulation ticks spent paused due to lagging remotes.
    pub stall_ticks: u64,
    /// Cumulative duplicate `PresentationCue`s suppressed during rollback replay.
    pub cues_suppressed: u64,
    /// Aggregate deterministic fault-injection statistics from [`SimFaultMesh`].
    pub fault_stats: SimFaultStats,
    /// Detected desyncs or stalls, each paired with its minimized [`NetReproBundle`].
    pub desyncs: Vec<NetFuzzDesync>,
    /// File paths written for minimized `*.netrepro.json` bundles, if persisted to disk.
    pub repro_paths: Vec<String>,
}

/// Generates a deterministic, varied [`InputFrame`] for `(seed, tick, player_id)` using `BLAKE3`.
#[must_use]
pub fn seeded_input_frame(seed: u64, tick: u64, player_id: u8) -> InputFrame {
    let mut hasher = blake3::Hasher::new();
    hasher.update(NET_FUZZ_INPUT_DOMAIN);
    hasher.update(&seed.to_le_bytes());
    hasher.update(&tick.to_le_bytes());
    hasher.update(&[player_id]);
    let digest = hasher.finalize();
    let b = digest.as_bytes();

    // Hold movement directions across short bursts so predictions are both meaningful and
    // periodically wrong — exercising rollback replays rather than pure static noise.
    let burst_tick = tick / 6;
    let mut burst_hasher = blake3::Hasher::new();
    burst_hasher.update(NET_FUZZ_INPUT_DOMAIN);
    burst_hasher.update(&seed.to_le_bytes());
    burst_hasher.update(&burst_tick.to_le_bytes());
    burst_hasher.update(&[player_id, 0xA5]);
    let bb = burst_hasher.finalize();
    let burst = bb.as_bytes();

    let move_x = match burst[0] % 3 {
        0 => -1,
        1 => 0,
        _ => 1,
    };
    let move_y = match burst[1] % 3 {
        0 => -1,
        1 => 0,
        _ => 1,
    };

    let aim_x = i16::from_le_bytes([burst[2], burst[3]]).clamp(-32767, 32767);
    let aim_y = i16::from_le_bytes([burst[4], burst[5]]).clamp(-32767, 32767);

    let mut buttons = 0_u16;
    if b[0] < 48 {
        buttons |= BUTTON_PRIMARY;
    }
    if b[1] < 24 {
        buttons |= BUTTON_DASH;
    }

    InputFrame::new(player_id, move_x, move_y, aim_x, aim_y, buttons).clamped()
}

/// Generates a full sorted sparse input schedule covering `0..=max_tick` for all peers.
#[must_use]
pub fn generate_input_schedule(seed: u64, num_players: u8, max_tick: u64) -> Vec<ReplayInputEntry> {
    let mut entries = Vec::new();
    for tick in 0..=max_tick {
        for pid in 0..num_players {
            let frame = seeded_input_frame(seed, tick, pid);
            let entry = ReplayInputEntry::from_frame(Tick::new(tick), frame);
            if !is_neutral_entry(&entry) {
                entries.push(entry);
            }
        }
    }
    entries
}

#[inline]
const fn is_neutral_entry(entry: &ReplayInputEntry) -> bool {
    entry.move_x == 0
        && entry.move_y == 0
        && entry.aim_x == 0
        && entry.aim_y == 0
        && entry.buttons == 0
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FuzzSnapshot {
    tick: Tick,
    positions: Vec<(i32, i32)>,
    velocities: Vec<(i32, i32)>,
    hp: Vec<i32>,
    cooldowns: Vec<u16>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    hit_counts: Vec<u32>,
    fault_bit: u64,
    hash: StateHash,
}

/// Fast, 100% deterministic multi-player integer [`SimRunner`] designed for
/// high-throughput rollback fuzzing with real cross-player collision & combat coupling.
#[derive(Clone, Debug)]
pub struct FuzzSim {
    num_players: usize,
    tick: Tick,
    positions: Vec<(i32, i32)>,
    velocities: Vec<(i32, i32)>,
    hp: Vec<i32>,
    cooldowns: Vec<u16>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    hit_counts: Vec<u32>,
    fault_bit: u64,
    inject_desync: Option<(u64, u8)>,
    snapshots: BTreeMap<Tick, FuzzSnapshot>,
    max_retained: usize,
}

impl FuzzSim {
    /// Creates a new deterministic [`FuzzSim`] for `num_players` with bounded checkpoint retention.
    #[must_use]
    pub fn new(num_players: usize, max_retained: usize) -> Self {
        let mut positions = Vec::with_capacity(num_players);
        for i in 0..num_players {
            positions.push(((i as i32) * 32, 0));
        }
        let mut sim = Self {
            num_players,
            tick: Tick::ZERO,
            positions,
            velocities: vec![(0, 0); num_players],
            hp: vec![100; num_players],
            cooldowns: vec![0; num_players],
            dash_counts: vec![0; num_players],
            fire_counts: vec![0; num_players],
            hit_counts: vec![0; num_players],
            fault_bit: 0,
            inject_desync: None,
            snapshots: BTreeMap::new(),
            max_retained: max_retained.max(16),
        };
        let snap = sim.capture();
        sim.snapshots.insert(Tick::ZERO, snap);
        sim
    }

    /// Configures a deterministic 1-bit state flip at post-step tick `at_tick`.
    #[must_use]
    pub const fn with_desync_bit_at(mut self, at_tick: u64, bit_index: u8) -> Self {
        self.inject_desync = Some((at_tick, bit_index & 63));
        self
    }

    fn compute_hash(&self) -> StateHash {
        let mut h = StateHasher::new();
        h.update_bytes(b"aetheria:net_fuzz:sim:v1");
        h.update_u64(self.tick.as_u64());
        h.update_u64(self.fault_bit);
        for i in 0..self.num_players {
            h.update_i64(i64::from(self.positions[i].0));
            h.update_i64(i64::from(self.positions[i].1));
            h.update_i64(i64::from(self.velocities[i].0));
            h.update_i64(i64::from(self.velocities[i].1));
            h.update_i64(i64::from(self.hp[i]));
            h.update_u32(u32::from(self.cooldowns[i]));
            h.update_u32(self.dash_counts[i]);
            h.update_u32(self.fire_counts[i]);
            h.update_u32(self.hit_counts[i]);
        }
        h.finalize()
    }

    fn capture(&self) -> FuzzSnapshot {
        FuzzSnapshot {
            tick: self.tick,
            positions: self.positions.clone(),
            velocities: self.velocities.clone(),
            hp: self.hp.clone(),
            cooldowns: self.cooldowns.clone(),
            dash_counts: self.dash_counts.clone(),
            fire_counts: self.fire_counts.clone(),
            hit_counts: self.hit_counts.clone(),
            fault_bit: self.fault_bit,
            hash: self.compute_hash(),
        }
    }

    fn restore(&mut self, snap: &FuzzSnapshot) {
        self.tick = snap.tick;
        self.positions.clone_from(&snap.positions);
        self.velocities.clone_from(&snap.velocities);
        self.hp.clone_from(&snap.hp);
        self.cooldowns.clone_from(&snap.cooldowns);
        self.dash_counts.clone_from(&snap.dash_counts);
        self.fire_counts.clone_from(&snap.fire_counts);
        self.hit_counts.clone_from(&snap.hit_counts);
        self.fault_bit = snap.fault_bit;
    }

    fn push_snapshot(&mut self, snap: FuzzSnapshot) {
        self.snapshots.insert(snap.tick, snap);
        while self.snapshots.len() > self.max_retained {
            if let Some(&oldest) = self.snapshots.keys().next() {
                self.snapshots.remove(&oldest);
            }
        }
    }
}

impl SimRunner for FuzzSim {
    fn tick(&self) -> Tick {
        self.tick
    }

    fn state_hash(&self) -> Result<StateHash, SimError> {
        Ok(self.compute_hash())
    }

    fn step(&mut self, inputs: &[InputFrame]) -> StepReport {
        let step_tick = self.tick;
        let mut presentation_cues = Vec::new();
        let mut sorted: Vec<InputFrame> = inputs.iter().copied().map(InputFrame::clamped).collect();
        sorted.sort_by_key(|f| f.player_id);

        for f in &sorted {
            let idx = usize::from(f.player_id);
            if idx >= self.num_players {
                continue;
            }
            self.cooldowns[idx] = self.cooldowns[idx].saturating_sub(1);
            let accel = if f.is_dash() { 6 } else { 2 };
            let vx = (self.velocities[idx].0 / 2).saturating_add(i32::from(f.move_x) * accel);
            let vy = (self.velocities[idx].1 / 2).saturating_add(i32::from(f.move_y) * accel);
            self.velocities[idx] = (vx.clamp(-24, 24), vy.clamp(-24, 24));
            self.positions[idx].0 = self.positions[idx]
                .0
                .saturating_add(self.velocities[idx].0)
                .clamp(-1024, 1024);
            self.positions[idx].1 = self.positions[idx]
                .1
                .saturating_add(self.velocities[idx].1)
                .clamp(-1024, 1024);

            if f.is_dash() {
                self.dash_counts[idx] = self.dash_counts[idx].wrapping_add(1);
                presentation_cues.push(PresentationCue::new(
                    step_tick,
                    "camera_shake",
                    Some(EntityId::new(idx as u32, 0)),
                    self.positions[idx].0 as f32,
                    self.positions[idx].1 as f32,
                    1.0,
                ));
            }
            if f.is_primary() && self.cooldowns[idx] == 0 {
                self.cooldowns[idx] = 6;
                self.fire_counts[idx] = self.fire_counts[idx].wrapping_add(1);
                presentation_cues.push(PresentationCue::new(
                    step_tick,
                    "sfx_pulse_fire",
                    Some(EntityId::new(idx as u32, 0)),
                    self.positions[idx].0 as f32,
                    self.positions[idx].1 as f32,
                    0.85,
                ));
                // Cross-player combat coupling so remote mispredictions affect local hashes.
                for other in 0..self.num_players {
                    if other == idx {
                        continue;
                    }
                    let dx = (self.positions[idx].0 - self.positions[other].0).abs();
                    let dy = (self.positions[idx].1 - self.positions[other].1).abs();
                    if dx.saturating_add(dy) <= 48 {
                        self.hit_counts[idx] = self.hit_counts[idx].wrapping_add(1);
                        let next_hp = self.hp[other] - 10;
                        self.hp[other] = if next_hp <= 0 { 100 } else { next_hp };
                        presentation_cues.push(PresentationCue::new(
                            step_tick,
                            "hit_confirm",
                            Some(EntityId::new(other as u32, 0)),
                            self.positions[other].0 as f32,
                            self.positions[other].1 as f32,
                            1.0,
                        ));
                    }
                }
            }
        }

        // Symmetric pairwise separation to couple peer positions deterministically.
        for i in 0..self.num_players {
            for j in (i + 1)..self.num_players {
                let dx = self.positions[j].0 - self.positions[i].0;
                let dy = self.positions[j].1 - self.positions[i].1;
                if dx.abs() < 8 && dy.abs() < 8 {
                    let push = if dx >= 0 { 1 } else { -1 };
                    self.positions[i].0 = self.positions[i].0.saturating_sub(push);
                    self.positions[j].0 = self.positions[j].0.saturating_add(push);
                }
            }
        }

        self.tick = step_tick.next();
        if let Some((at_tick, bit_index)) = self.inject_desync
            && self.tick.as_u64() == at_tick
        {
            self.fault_bit ^= 1_u64 << bit_index;
        }

        let snap = self.capture();
        let hash = snap.hash;
        self.push_snapshot(snap);

        StepReport {
            tick: self.tick,
            hash,
            events: Vec::new(),
            presentation_cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn run(&mut self, req: &RunRequest) -> RunReport {
        let start_tick = self.tick;
        let mut tick_hashes = Vec::new();
        let mut presentation_cues = Vec::new();
        for _ in 0..req.ticks {
            let frames = req.inputs.frames_at(self.tick);
            let r = self.step(&frames);
            tick_hashes.push((r.tick, r.hash));
            presentation_cues.extend(r.presentation_cues);
        }
        RunReport {
            start_tick,
            end_tick: self.tick,
            final_hash: self.compute_hash(),
            tick_hashes,
            events: Vec::new(),
            presentation_cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn rewind(&mut self, target_tick: Tick) -> Result<RewindReport, SimError> {
        if target_tick > self.tick {
            return Err(SimError::CannotRewindForward {
                current: self.tick,
                target: target_tick,
            });
        }
        let Some(snap) = self.snapshots.get(&target_tick).cloned() else {
            return Err(SimError::CheckpointEvicted {
                target: target_tick,
                oldest: self.snapshots.keys().next().copied(),
            });
        };
        self.restore(&snap);
        self.snapshots.retain(|&t, _| t <= target_tick);
        Ok(RewindReport {
            tick: target_tick,
            hash: snap.hash,
            restored_from_checkpoint: target_tick,
            replayed_ticks: 0,
        })
    }

    fn diff(
        &self,
        tick_a: Tick,
        tick_b: Tick,
        _mode: DiffMode,
        _max_entries: usize,
    ) -> Result<WorldDiff, SimError> {
        let snap_a = self
            .snapshots
            .get(&tick_a)
            .ok_or(SimError::CheckpointNotFound(tick_a))?;
        let snap_b = self
            .snapshots
            .get(&tick_b)
            .ok_or(SimError::CheckpointNotFound(tick_b))?;
        let mut modified = Vec::new();
        if snap_a.fault_bit != snap_b.fault_bit {
            modified.push(ModifiedEntry {
                entity_id: EntityId::new(0, 0),
                component: "net_fuzz.state".to_string(),
                path: "fault_bit".to_string(),
                from: json!(snap_a.fault_bit),
                to: json!(snap_b.fault_bit),
            });
        }
        for i in 0..self.num_players.min(snap_a.positions.len()) {
            if snap_a.positions[i] != snap_b.positions[i] {
                modified.push(ModifiedEntry {
                    entity_id: EntityId::new(i as u32, 0),
                    component: "net_fuzz.player".to_string(),
                    path: "position".to_string(),
                    from: json!(snap_a.positions[i]),
                    to: json!(snap_b.positions[i]),
                });
            }
        }
        Ok(WorldDiff {
            spawned: Vec::new(),
            despawned: Vec::new(),
            modified,
            omitted_count: 0,
            hash_a: snap_a.hash,
            hash_b: snap_b.hash,
        })
    }
}

/// Runs deterministic multi-peer rollback fuzzing using the built-in [`FuzzSim`].
pub fn run_net_fuzz(config: &NetFuzzConfig) -> Result<NetFuzzReport, VerifyError> {
    run_net_fuzz_with_injection(config, None)
}

/// Runs deterministic multi-peer rollback fuzzing with an optional 1-bit state divergence injection.
pub fn run_net_fuzz_with_injection(
    config: &NetFuzzConfig,
    injection: Option<DesyncInjection>,
) -> Result<NetFuzzReport, VerifyError> {
    config.validate()?;
    let num_players = usize::from(config.num_players);
    let max_retained = config
        .rollback_config
        .sync_check_interval_ticks
        .max(config.max_prediction_stall_ticks)
        .saturating_mul(4)
        .max(128) as usize;

    run_net_fuzz_with(config, move |pid| {
        let sim = FuzzSim::new(num_players, max_retained);
        match injection {
            Some(inj) if inj.target_player_id == pid => {
                sim.with_desync_bit_at(inj.at_tick, inj.bit_index)
            }
            _ => sim,
        }
    })
}

/// Runs deterministic multi-peer rollback fuzzing using a caller-supplied [`SimRunner`] factory.
///
/// Every peer's confirmed tick `BLAKE3` state hash is checked byte-for-byte against Peer 0 as
/// the confirmed frontier advances. When any checksum mismatch, confirmed hash divergence, or
/// stall timeout occurs, `ddmin` shrinks the fault profile and input schedule into a compact,
/// replayable [`NetReproBundle`] verified via [`verify_net_repro`].
pub fn run_net_fuzz_with<B, F>(
    config: &NetFuzzConfig,
    mut make_sim: F,
) -> Result<NetFuzzReport, VerifyError>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    config.validate()?;
    let profile = config.effective_fault_profile();
    let ticks_per_peer = config.ticks_per_peer();
    let target_tick = Tick::new(ticks_per_peer);
    let num_players = config.num_players;
    let delay = u64::from(config.rollback_config.input_delay_ticks);
    let sync_interval = u64::from(config.rollback_config.sync_check_interval_ticks);

    let mesh = SimFaultMesh::new(num_players, config.seed, profile)
        .map_err(|e| VerifyError::PlaytestFailed(format!("SimFaultMesh init failed: {e}")))?;

    let mut sessions: Vec<RollbackSession<B, SimFaultTransport>> =
        Vec::with_capacity(usize::from(num_players));
    for pid in 0..num_players {
        let transport = mesh
            .create_transport(pid)
            .map_err(|e| VerifyError::PlaytestFailed(format!("transport init failed: {e}")))?;
        let cfg = config.rollback_config_for_peer(pid);
        let session = RollbackSession::new(make_sim(pid), transport, cfg)
            .map_err(|e| VerifyError::PlaytestFailed(format!("RollbackSession init failed: {e}")))?
            .with_seed(config.seed)
            .with_spec_hash(config.spec_hash.clone())
            .with_fault_profile(profile);
        sessions.push(session);
    }

    // Generous step budget accounting for mobile_poor latency/jitter/loss stalls.
    let max_steps = ticks_per_peer
        .saturating_mul(4)
        .saturating_add(sync_interval.saturating_mul(4))
        .saturating_add(240);

    let mut total_rollbacks = 0_u64;
    let mut checksums_ok = 0_u64;
    let mut stall_events = 0_u64;
    let mut confirmed_ticks_checked = 0_u64;
    let mut last_checked_tick: Option<Tick> = None;
    let mut final_hashes: BTreeMap<u8, StateHash> = BTreeMap::new();

    struct PendingFailure {
        kind: NetFuzzFailureKind,
        peer_id: u8,
        tick: u64,
        local_hash: String,
        remote_hash: String,
        world_diff_entries: usize,
        grace_steps_left: u64,
    }

    let mut pending_failure: Option<PendingFailure> = None;
    let mut reached_target = false;

    for _ in 0..max_steps {
        let mut all_confirmed = true;
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            let events = if session.tick() < target_tick {
                let input_tick = session.tick().as_u64().saturating_add(delay);
                let frame = seeded_input_frame(config.seed, input_tick, pid);
                session.advance_tick(frame)
            } else {
                session.poll_network()
            }
            .map_err(|e| VerifyError::PlaytestFailed(format!("peer {pid} step failed: {e}")))?;

            for ev in events {
                match ev {
                    RollbackEvent::RollbackExecuted { .. } => total_rollbacks += 1,
                    RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                    RollbackEvent::PeerStalled { .. } => stall_events += 1,
                    RollbackEvent::PeerReconnected { .. } => {}
                    RollbackEvent::DesyncDetected {
                        tick,
                        local_hash,
                        remote_hash,
                        ..
                    } => {
                        let diff_len = session.last_desync_diff().map_or(0, |d| {
                            d.spawned.len() + d.despawned.len() + d.modified.len()
                        });
                        pending_failure = Some(PendingFailure {
                            kind: NetFuzzFailureKind::ChecksumMismatch,
                            peer_id: pid,
                            tick,
                            local_hash: local_hash.to_hex(),
                            remote_hash: remote_hash.to_hex(),
                            world_diff_entries: diff_len,
                            grace_steps_left: 0,
                        });
                    }
                }
            }
            if session.confirmed_state_tick() < target_tick {
                all_confirmed = false;
            }
        }

        mesh.advance_tick();

        if let Some(pf) = &pending_failure
            && pf.kind == NetFuzzFailureKind::ChecksumMismatch
        {
            break;
        }

        // Verify every newly confirmed tick hash byte-for-byte across all peers.
        let common_confirmed = sessions
            .iter()
            .map(RollbackSession::confirmed_state_tick)
            .min()
            .unwrap_or(Tick::ZERO);
        let start_check = last_checked_tick.map_or(0, |t| t.as_u64().saturating_add(1));
        if common_confirmed.as_u64() >= start_check {
            for t_val in start_check..=common_confirmed.as_u64() {
                let t = Tick::new(t_val);
                let mut hashes = Vec::with_capacity(usize::from(num_players));
                let mut all_present = true;
                for s in &sessions {
                    if let Some(h) = s.hash_at(t) {
                        hashes.push(h);
                    } else {
                        all_present = false;
                        break;
                    }
                }
                if !all_present {
                    continue;
                }
                let h0 = hashes[0];
                for (pid, &hp) in hashes.iter().enumerate() {
                    final_hashes.insert(pid as u8, hp);
                    if pid > 0 && hp != h0 && pending_failure.is_none() {
                        // Give RollbackSession up to one sync-check interval (+ transit slack)
                        // to emit the canonical DesyncDetected event.
                        pending_failure = Some(PendingFailure {
                            kind: NetFuzzFailureKind::ConfirmedHashMismatch,
                            peer_id: pid as u8,
                            tick: t_val,
                            local_hash: h0.to_hex(),
                            remote_hash: hp.to_hex(),
                            world_diff_entries: 0,
                            grace_steps_left: sync_interval.saturating_add(24),
                        });
                    }
                }
                confirmed_ticks_checked += 1;
                last_checked_tick = Some(t);
            }
        }

        if let Some(pf) = &mut pending_failure {
            if pf.grace_steps_left == 0 {
                break;
            }
            pf.grace_steps_left = pf.grace_steps_left.saturating_sub(1);
        }

        if all_confirmed && pending_failure.is_none() {
            reached_target = true;
            break;
        }
    }

    // Drain any in-flight checksum frames if we reached the target cleanly.
    if reached_target && pending_failure.is_none() {
        for _ in 0..80 {
            mesh.advance_tick();
            for (idx, session) in sessions.iter_mut().enumerate() {
                let pid = idx as u8;
                let events = session.poll_network().map_err(|e| {
                    VerifyError::PlaytestFailed(format!("peer {pid} drain poll failed: {e}"))
                })?;
                for ev in events {
                    match ev {
                        RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                        RollbackEvent::RollbackExecuted { .. } => total_rollbacks += 1,
                        RollbackEvent::PeerStalled { .. } => stall_events += 1,
                        RollbackEvent::PeerReconnected { .. } => {}
                        RollbackEvent::DesyncDetected {
                            tick,
                            local_hash,
                            remote_hash,
                            ..
                        } => {
                            let diff_len = session.last_desync_diff().map_or(0, |d| {
                                d.spawned.len() + d.despawned.len() + d.modified.len()
                            });
                            pending_failure = Some(PendingFailure {
                                kind: NetFuzzFailureKind::ChecksumMismatch,
                                peer_id: pid,
                                tick,
                                local_hash: local_hash.to_hex(),
                                remote_hash: remote_hash.to_hex(),
                                world_diff_entries: diff_len,
                                grace_steps_left: 0,
                            });
                        }
                    }
                }
            }
            if pending_failure.is_some() {
                break;
            }
        }
    }

    let final_confirmed_tick = sessions
        .iter()
        .map(RollbackSession::confirmed_state_tick)
        .min()
        .unwrap_or(Tick::ZERO)
        .as_u64();

    // Ensure final hashes correspond to `target_tick` when reached.
    if reached_target {
        for (idx, s) in sessions.iter().enumerate() {
            if let Some(h) = s.hash_at(target_tick) {
                final_hashes.insert(idx as u8, h);
            }
        }
    }

    let max_rollback_depth = sessions
        .iter()
        .map(|s| s.stats().max_rollback_depth)
        .max()
        .unwrap_or(0);
    let total_ticks_replayed: u64 = sessions.iter().map(|s| s.stats().ticks_replayed).sum();
    let over_budget_rollbacks: u64 = sessions
        .iter()
        .map(|s| s.stats().over_budget_rollbacks)
        .sum();
    let stall_ticks: u64 = sessions.iter().map(|s| s.stats().stall_ticks).sum();
    let cues_suppressed: u64 = sessions.iter().map(|s| s.stats().cues_suppressed).sum();
    let peer_ticks: u64 = sessions
        .iter()
        .map(|s| s.confirmed_state_tick().as_u64())
        .sum();

    let final_confirmed_hashes: BTreeMap<u8, String> = final_hashes
        .iter()
        .map(|(&pid, hash)| (pid, hash.to_hex()))
        .collect();
    let all_confirmed_hashes_equal = if final_confirmed_hashes.len() == usize::from(num_players) {
        let mut iter = final_confirmed_hashes.values();
        let first = iter.next();
        first.is_some_and(|h0| iter.all(|h| h == h0))
    } else {
        false
    };

    let mut desyncs = Vec::new();
    let failure_info = if let Some(pf) = pending_failure {
        Some(pf)
    } else if !reached_target {
        let lagging_pid = sessions
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| s.confirmed_state_tick())
            .map_or(0, |(idx, _)| idx as u8);
        Some(PendingFailure {
            kind: NetFuzzFailureKind::StallTimeout,
            peer_id: lagging_pid,
            tick: final_confirmed_tick,
            local_hash: String::new(),
            remote_hash: String::new(),
            world_diff_entries: 0,
            grace_steps_left: 0,
        })
    } else {
        None
    };

    if let Some(pf) = failure_info {
        let input_horizon = pf.tick.saturating_add(delay);
        let original_inputs = generate_input_schedule(config.seed, num_players, input_horizon);
        let original_bundle = NetReproBundle {
            format_version: NETREPRO_FORMAT_VERSION,
            seed: config.seed,
            spec_hash: config.spec_hash.clone(),
            num_players,
            rollback_config: config.rollback_config,
            fault_profile: profile,
            mismatch_tick: pf.tick,
            inputs: original_inputs,
            local_hash: pf.local_hash.clone(),
            remote_hash: pf.remote_hash.clone(),
        };

        let minimized = minimize_net_repro_bundle(
            &original_bundle,
            pf.kind,
            config.max_minimize_attempts,
            config.max_prediction_stall_ticks,
            &mut make_sim,
        )?;

        desyncs.push(NetFuzzDesync {
            kind: pf.kind,
            peer_id: pf.peer_id,
            tick: minimized.bundle.mismatch_tick,
            local_hash: minimized.bundle.local_hash.clone(),
            remote_hash: minimized.bundle.remote_hash.clone(),
            original_inputs: original_bundle.inputs.len(),
            minimized_inputs: minimized.bundle.inputs.len(),
            original_fault_profile: profile,
            minimized_fault_profile: minimized.bundle.fault_profile,
            minimization_attempts: minimized.attempts,
            repro_verified: minimized.repro_verified,
            world_diff_entries: pf.world_diff_entries,
            repro_bundle: minimized.bundle,
        });
    }

    let passed = desyncs.is_empty() && all_confirmed_hashes_equal && reached_target;

    Ok(NetFuzzReport {
        passed,
        preset: config.preset,
        fault_profile: profile,
        seed: config.seed,
        num_players,
        target_peer_ticks: config.peer_ticks,
        peer_ticks,
        ticks_per_peer,
        confirmed_ticks_checked,
        final_confirmed_tick,
        final_confirmed_hashes,
        all_confirmed_hashes_equal,
        total_rollbacks,
        max_rollback_depth,
        total_ticks_replayed,
        over_budget_rollbacks,
        checksums_ok,
        stall_events,
        stall_ticks,
        cues_suppressed,
        fault_stats: mesh.stats(),
        desyncs,
        repro_paths: Vec::new(),
    })
}

/// Persists all minimized `*.netrepro.json` bundles in `report` into `out_dir` and updates
/// `report.repro_paths` with their canonicalized file paths.
pub fn write_repro_bundles(
    report: &mut NetFuzzReport,
    out_dir: &Path,
) -> Result<Vec<String>, VerifyError> {
    if report.desyncs.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(out_dir)
        .map_err(|e| VerifyError::Json(format!("failed to create repro dir: {e}")))?;

    let mut written = Vec::with_capacity(report.desyncs.len());
    for (idx, desync) in report.desyncs.iter().enumerate() {
        let filename = format!(
            "{}_seed{}_tick{}_{}.netrepro.json",
            report.preset.as_str(),
            report.seed,
            desync.tick,
            idx
        );
        let path = out_dir.join(filename);
        let json = desync
            .repro_bundle
            .to_canonical_json()
            .map_err(|e| VerifyError::Json(format!("failed to serialize netrepro bundle: {e}")))?;
        fs::write(&path, json)
            .map_err(|e| VerifyError::Json(format!("failed to write netrepro bundle: {e}")))?;
        written.push(path.to_string_lossy().into_owned());
    }
    report.repro_paths.clone_from(&written);
    Ok(written)
}

/// Outcome returned by [`minimize_net_repro_bundle`].
#[derive(Clone, Debug, PartialEq)]
pub struct NetReproMinimization {
    /// Minimized, canonical `*.netrepro.json` bundle.
    pub bundle: NetReproBundle,
    /// Total replay evaluations consumed during minimization.
    pub attempts: usize,
    /// Whether the final minimized bundle reproduced the failure offline.
    pub repro_verified: bool,
}

#[derive(Clone, Debug)]
struct EvalOutcome {
    mismatch_tick: u64,
    local_hash: String,
    remote_hash: String,
    exact_verified: bool,
}

fn eval_bundle_reproduces<B, F>(
    candidate: &NetReproBundle,
    kind: NetFuzzFailureKind,
    max_prediction_stall_ticks: u32,
    make_sim: &mut F,
) -> Option<EvalOutcome>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    match kind {
        NetFuzzFailureKind::ChecksumMismatch | NetFuzzFailureKind::ConfirmedHashMismatch => {
            let report = verify_net_repro(candidate, &mut *make_sim).ok()?;
            if report.any_desync_detected {
                let tick = report.first_desync_tick.unwrap_or(candidate.mismatch_tick);
                let local_hash = report
                    .observed_local_hash
                    .map_or_else(String::new, |h| h.to_hex());
                let remote_hash = report
                    .observed_remote_hash
                    .map_or_else(String::new, |h| h.to_hex());
                return Some(EvalOutcome {
                    mismatch_tick: tick,
                    local_hash,
                    remote_hash,
                    exact_verified: report.reproduced_exact_mismatch,
                });
            }
            if kind == NetFuzzFailureKind::ConfirmedHashMismatch
                && report.peer_hashes_at_mismatch_tick.len() == usize::from(candidate.num_players)
            {
                let mut iter = report.peer_hashes_at_mismatch_tick.values();
                if let Some(&h0) = iter.next()
                    && let Some(&diff_h) = iter.find(|&&h| h != h0)
                {
                    return Some(EvalOutcome {
                        mismatch_tick: candidate.mismatch_tick,
                        local_hash: h0.to_hex(),
                        remote_hash: diff_h.to_hex(),
                        exact_verified: true,
                    });
                }
            }
            None
        }
        NetFuzzFailureKind::StallTimeout => {
            if check_bundle_stalls(candidate, max_prediction_stall_ticks, make_sim) {
                Some(EvalOutcome {
                    mismatch_tick: candidate.mismatch_tick,
                    local_hash: String::new(),
                    remote_hash: String::new(),
                    exact_verified: true,
                })
            } else {
                None
            }
        }
    }
}

fn check_bundle_stalls<B, F>(
    bundle: &NetReproBundle,
    max_prediction_stall_ticks: u32,
    make_sim: &mut F,
) -> bool
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    let Ok(mesh) = SimFaultMesh::new(bundle.num_players, bundle.seed, bundle.fault_profile) else {
        return false;
    };
    let inputs = bundle.input_table();
    let delay = u64::from(bundle.rollback_config.input_delay_ticks);
    let target_tick = Tick::new(bundle.mismatch_tick.saturating_add(1));

    let mut sessions = Vec::with_capacity(usize::from(bundle.num_players));
    for pid in 0..bundle.num_players {
        let Ok(transport) = mesh.create_transport(pid) else {
            return false;
        };
        let mut cfg = bundle
            .rollback_config
            .to_rollback_config(bundle.num_players, pid);
        cfg.max_prediction_stall_ticks = max_prediction_stall_ticks;
        let Ok(session) = RollbackSession::new(make_sim(pid), transport, cfg) else {
            return false;
        };
        sessions.push(session);
    }

    let max_steps = target_tick.as_u64().saturating_mul(2).saturating_add(120);
    for _ in 0..max_steps {
        let mut all_done = true;
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            let input_tick = session.tick().saturating_add(delay);
            let frame = inputs
                .get(&input_tick)
                .and_then(|m| m.get(&pid))
                .copied()
                .unwrap_or_else(|| InputFrame::neutral(pid));
            if session.advance_tick(frame).is_err() {
                return true;
            }
            if session.confirmed_state_tick() < target_tick {
                all_done = false;
            }
        }
        mesh.advance_tick();
        if all_done {
            return false;
        }
    }
    true
}

/// Deterministically shrinks a failing [`NetReproBundle`] using staged `ddmin`:
///
/// 1. Prune inputs past `mismatch_tick` and neutral frames.
/// 2. Minimize `fault_profile` (try `FaultProfile::perfect()`, then zero/bisect each dimension).
/// 3. Minimize `inputs` (try `[]`, then chunked `ddmin` removal, then button/aim stripping).
/// 4. Refresh `(mismatch_tick, local_hash, remote_hash)` from the winning candidate and verify
///    offline replay determinism via [`verify_net_repro`].
pub fn minimize_net_repro_bundle<B, F>(
    original: &NetReproBundle,
    kind: NetFuzzFailureKind,
    max_attempts: usize,
    max_prediction_stall_ticks: u32,
    make_sim: &mut F,
) -> Result<NetReproMinimization, VerifyError>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    let mut attempts = 0_usize;
    let mut try_eval = |attempts: &mut usize, cand: &NetReproBundle| -> Option<EvalOutcome> {
        if *attempts >= max_attempts {
            return None;
        }
        *attempts += 1;
        eval_bundle_reproduces(cand, kind, max_prediction_stall_ticks, make_sim)
    };

    // Baseline verification of original bundle.
    let Some(mut best_outcome) = try_eval(&mut attempts, original) else {
        return Ok(NetReproMinimization {
            bundle: original.clone(),
            attempts,
            repro_verified: false,
        });
    };

    let mut current = original.clone();
    current.mismatch_tick = best_outcome.mismatch_tick;
    current.local_hash.clone_from(&best_outcome.local_hash);
    current.remote_hash.clone_from(&best_outcome.remote_hash);

    // Stage 1: Drop neutral entries and entries beyond `mismatch_tick + input_delay_ticks`.
    let horizon = current
        .mismatch_tick
        .saturating_add(u64::from(current.rollback_config.input_delay_ticks));
    let mut pruned_inputs: Vec<ReplayInputEntry> = current
        .inputs
        .iter()
        .copied()
        .filter(|e| e.tick <= horizon && !is_neutral_entry(e))
        .collect();
    pruned_inputs.sort_by_key(|e| (e.tick, e.player_id));
    if pruned_inputs.len() < current.inputs.len() {
        let mut cand = current.clone();
        cand.inputs.clone_from(&pruned_inputs);
        if let Some(out) = try_eval(&mut attempts, &cand) {
            current.inputs = pruned_inputs;
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            best_outcome = out;
        }
    }

    // Stage 2: Fault profile reduction (perfect -> zero each dim -> bisect remaining dims).
    if current.fault_profile != FaultProfile::perfect() && attempts < max_attempts {
        let mut cand = current.clone();
        cand.fault_profile = FaultProfile::perfect();
        if let Some(out) = try_eval(&mut attempts, &cand) {
            current.fault_profile = FaultProfile::perfect();
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            best_outcome = out;
        } else {
            // Try zeroing or bisecting each fault dimension deterministically.
            minimize_fault_profile(
                &mut current,
                &mut best_outcome,
                &mut attempts,
                &mut try_eval,
            );
        }
    }

    // Stage 3: Input schedule reduction (try empty -> chunked ddmin -> button/aim strip).
    if !current.inputs.is_empty() && attempts < max_attempts {
        let mut empty_cand = current.clone();
        empty_cand.inputs.clear();
        if let Some(out) = try_eval(&mut attempts, &empty_cand) {
            current.inputs.clear();
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            best_outcome = out;
        } else {
            let mut entries = current.inputs.clone();
            let mut num_chunks = 2_usize;
            while entries.len() > 1 && num_chunks <= entries.len() && attempts < max_attempts {
                let chunk_size = entries.len().div_ceil(num_chunks);
                let mut removed_any = false;
                let mut start = 0_usize;
                while start < entries.len() && attempts < max_attempts {
                    let end = (start + chunk_size).min(entries.len());
                    if end == start {
                        break;
                    }
                    let mut trial_entries = Vec::with_capacity(entries.len() - (end - start));
                    trial_entries.extend_from_slice(&entries[..start]);
                    trial_entries.extend_from_slice(&entries[end..]);
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial_entries);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial_entries;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                        removed_any = true;
                    } else {
                        start = end;
                    }
                }
                if removed_any {
                    num_chunks = num_chunks.saturating_sub(1).max(2);
                } else if num_chunks >= entries.len() {
                    break;
                } else {
                    num_chunks = (num_chunks * 2).min(entries.len());
                }
            }

            // Stage 3b: Strip single-entry fields (movement, aim, buttons) if budget remains.
            for idx in 0..entries.len() {
                if attempts >= max_attempts {
                    break;
                }
                if entries[idx].move_x != 0 || entries[idx].move_y != 0 {
                    let mut trial = entries.clone();
                    trial[idx].move_x = 0;
                    trial[idx].move_y = 0;
                    if is_neutral_entry(&trial[idx]) {
                        trial.remove(idx);
                        let mut cand = current.clone();
                        cand.inputs.clone_from(&trial);
                        if let Some(out) = try_eval(&mut attempts, &cand) {
                            entries = trial;
                            current.inputs.clone_from(&entries);
                            current.mismatch_tick = out.mismatch_tick;
                            current.local_hash.clone_from(&out.local_hash);
                            current.remote_hash.clone_from(&out.remote_hash);
                            best_outcome = out;
                            break;
                        }
                        continue;
                    }
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                    }
                }
                if (entries[idx].aim_x != 0 || entries[idx].aim_y != 0) && attempts < max_attempts {
                    let mut trial = entries.clone();
                    trial[idx].aim_x = 0;
                    trial[idx].aim_y = 0;
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                    }
                }
                let buttons = entries[idx].buttons;
                for bit in 0..16_u16 {
                    if attempts >= max_attempts {
                        break;
                    }
                    let mask = 1_u16 << bit;
                    if (buttons & mask) == 0 {
                        continue;
                    }
                    let mut trial = entries.clone();
                    trial[idx].buttons &= !mask;
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                    }
                }
            }

            current.inputs = entries;
            current.inputs.retain(|e| !is_neutral_entry(e));
        }
    }

    current.inputs.sort_by_key(|e| (e.tick, e.player_id));
    current.fault_profile = current.fault_profile.canonicalized();

    // Stage 4: Final exact offline verification pass against `verify_net_repro`.
    let repro_verified = eval_bundle_reproduces(
        &current,
        kind,
        max_prediction_stall_ticks,
        make_sim,
    )
    .is_some_and(|out| out.exact_verified || (!best_outcome.local_hash.is_empty() && out.local_hash == best_outcome.local_hash && out.remote_hash == best_outcome.remote_hash));

    Ok(NetReproMinimization {
        bundle: current,
        attempts,
        repro_verified,
    })
}

fn minimize_fault_profile<F>(
    current: &mut NetReproBundle,
    best_outcome: &mut EvalOutcome,
    attempts: &mut usize,
    try_eval: &mut F,
) where
    F: FnMut(&mut usize, &NetReproBundle) -> Option<EvalOutcome>,
{
    let try_profile = |current: &mut NetReproBundle,
                       best_outcome: &mut EvalOutcome,
                       attempts: &mut usize,
                       try_eval: &mut F,
                       profile: FaultProfile|
     -> bool {
        let mut cand = current.clone();
        cand.fault_profile = profile.canonicalized();
        if let Some(out) = try_eval(attempts, &cand) {
            current.fault_profile = cand.fault_profile;
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            *best_outcome = out;
            true
        } else {
            false
        }
    };

    // Reduce probability dimensions first, then latency/jitter.
    for dim in 0..3 {
        let val = match dim {
            0 => current.fault_profile.duplicate_pct,
            1 => current.fault_profile.reorder_pct,
            _ => current.fault_profile.drop_pct,
        };
        if val == 0.0 {
            continue;
        }
        let mut zeroed = current.fault_profile;
        match dim {
            0 => zeroed.duplicate_pct = 0.0,
            1 => zeroed.reorder_pct = 0.0,
            _ => zeroed.drop_pct = 0.0,
        }
        if !try_profile(current, best_outcome, attempts, try_eval, zeroed) {
            let mut lo = 0.0_f64;
            let mut hi = val;
            for _ in 0..4 {
                let mid = (lo + hi) * 0.5;
                let mut probe = current.fault_profile;
                match dim {
                    0 => probe.duplicate_pct = mid,
                    1 => probe.reorder_pct = mid,
                    _ => probe.drop_pct = mid,
                }
                if try_profile(current, best_outcome, attempts, try_eval, probe) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
        }
    }

    if current.fault_profile.jitter_ms > 0 {
        let mut zeroed = current.fault_profile;
        zeroed.jitter_ms = 0;
        let _ = try_profile(current, best_outcome, attempts, try_eval, zeroed);
    }

    if current.fault_profile.rtt_ms > 0 {
        let mut zeroed = current.fault_profile;
        zeroed.rtt_ms = 0;
        if !try_profile(current, best_outcome, attempts, try_eval, zeroed) {
            let mut lo = 0_u32;
            let mut hi = current.fault_profile.rtt_ms;
            for _ in 0..4 {
                if hi <= lo + 1 {
                    break;
                }
                let mid = lo + (hi - lo) / 2;
                let mut probe = current.fault_profile;
                probe.rtt_ms = mid;
                if try_profile(current, best_outcome, attempts, try_eval, probe) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
        }
    }
}
