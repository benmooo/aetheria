//! `net.session` handler (`aetheria_net::{RollbackSession, SimFaultMesh}`).

use std::collections::BTreeMap;

use aetheria_blueprint::build_blueprint_sim;
use aetheria_net::{
    FaultProfile, RollbackConfig, RollbackEvent, RollbackSession, RollbackStats, SimFaultMesh,
    SimFaultStats, SimFaultTransport,
};
use aetheria_sim::{InputFrame, SimWorld};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ErrorCode, ProtocolError};

/// Active local multi-peer rollback session backed by [`SimFaultMesh`].
pub struct LocalNetSession {
    pub session_id: String,
    pub num_players: u8,
    pub seed: u64,
    pub level_id: String,
    pub fault_profile: FaultProfile,
    pub mesh: SimFaultMesh,
    pub peers: Vec<RollbackSession<SimWorld, SimFaultTransport>>,
}

/// Operation executed by `net.session`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetSessionAction {
    /// Create a local multi-peer `RollbackSession` mesh over `SimFaultMesh`.
    Start,
    /// Advance all peers by `ticks` using optional per-peer inputs.
    Step,
    /// Inspect peer ticks, hashes, rollback stats, and fault mesh counters.
    Inspect,
    /// Tear down and drop the local session.
    Teardown,
}

/// Params for `net.session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetSessionParams {
    /// Session action (`start`, `step`, `inspect`, `teardown`).
    pub action: NetSessionAction,
    /// Session identifier (required for `step`, `inspect`, `teardown`).
    #[serde(default)]
    pub session_id: Option<String>,
    /// Number of peers (`2..=4`, default `2`).
    #[serde(default)]
    pub num_players: Option<u8>,
    /// Deterministic seed (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Blueprint level ID (default `"floor_01_hub"`).
    #[serde(default)]
    pub level_id: Option<String>,
    /// Fault preset (`perfect`, `lan_clean`, `broadband_jitter`, `mobile_poor`).
    #[serde(default)]
    pub profile: Option<String>,
    /// Max rollback window in ticks (default `8`).
    #[serde(default)]
    pub max_rollback_ticks: Option<u32>,
    /// Fixed input delay in ticks (default `2`).
    #[serde(default)]
    pub input_delay_ticks: Option<u32>,
    /// Checksum exchange interval in ticks (default `30`).
    #[serde(default)]
    pub sync_check_interval_ticks: Option<u32>,
    /// Max prediction stall window in ticks (default `12`).
    #[serde(default)]
    pub max_prediction_stall_ticks: Option<u32>,
    /// Number of ticks to advance on `step` (default `1`).
    #[serde(default)]
    pub ticks: Option<u32>,
    /// Optional per-player inputs used on `step`.
    #[serde(default)]
    pub inputs: Vec<InputFrame>,
}

/// Event entry emitted by `net.session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetSessionEventView {
    /// Local player ID of the peer that emitted this event.
    pub peer_id: u8,
    /// Event kind (`rollback_executed`, `checksum_ok`, `desync_detected`, `peer_stalled`, `peer_reconnected`).
    pub kind: String,
    /// Relevant simulation tick, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick: Option<u64>,
    /// Structured event payload.
    pub detail: Value,
}

/// Result for `net.session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetSessionResult {
    /// Stable local session identifier.
    pub session_id: String,
    /// Lifecycle status (`"active"` or `"closed"`).
    pub status: String,
    /// Peer 0 simulation tick.
    pub tick: u64,
    /// Current tick of every peer.
    pub peer_ticks: Vec<u64>,
    /// Current `BLAKE3` state hash hex of every peer.
    pub peer_hashes: Vec<String>,
    /// Number of players in the session.
    pub num_players: u8,
    /// Active fault profile parameters.
    pub fault_profile: FaultProfile,
    /// Cumulative rollback stats per peer.
    pub rollback_stats: Vec<RollbackStatsView>,
    /// Cumulative fault-mesh stats.
    pub mesh_stats: SimFaultStatsView,
    /// Rollback events emitted during this call.
    pub events: Vec<NetSessionEventView>,
}

/// `JsonSchema`-enabled mirror of [`RollbackStats`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RollbackStatsView {
    pub ticks_advanced: u64,
    pub stall_ticks: u64,
    pub rollbacks_executed: u64,
    pub ticks_replayed: u64,
    pub max_rollback_depth: u32,
    pub over_budget_rollbacks: u64,
    pub checksums_sent: u64,
    pub checksums_ok: u64,
    pub desyncs_detected: u64,
    pub cues_suppressed: u64,
    pub packets_sent: u64,
    pub packets_received: u64,
    pub packets_ignored: u64,
}

impl From<RollbackStats> for RollbackStatsView {
    fn from(s: RollbackStats) -> Self {
        Self {
            ticks_advanced: s.ticks_advanced,
            stall_ticks: s.stall_ticks,
            rollbacks_executed: s.rollbacks_executed,
            ticks_replayed: s.ticks_replayed,
            max_rollback_depth: s.max_rollback_depth,
            over_budget_rollbacks: s.over_budget_rollbacks,
            checksums_sent: s.checksums_sent,
            checksums_ok: s.checksums_ok,
            desyncs_detected: s.desyncs_detected,
            cues_suppressed: s.cues_suppressed,
            packets_sent: s.packets_sent,
            packets_received: s.packets_received,
            packets_ignored: s.packets_ignored,
        }
    }
}

/// `JsonSchema`-enabled mirror of [`SimFaultStats`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimFaultStatsView {
    pub packets_sent: u64,
    pub packets_delivered: u64,
    pub packets_dropped: u64,
    pub packets_reordered: u64,
    pub packets_duplicated: u64,
}

impl From<SimFaultStats> for SimFaultStatsView {
    fn from(s: SimFaultStats) -> Self {
        Self {
            packets_sent: s.packets_sent,
            packets_delivered: s.packets_delivered,
            packets_reordered: s.packets_reordered,
            packets_dropped: s.packets_dropped,
            packets_duplicated: s.packets_duplicated,
        }
    }
}

pub fn handle_net_session(
    net_sessions: &mut BTreeMap<String, LocalNetSession>,
    next_seq: &mut u64,
    p: NetSessionParams,
) -> Result<NetSessionResult, ProtocolError> {
    match p.action {
        NetSessionAction::Start => {
            let num_players = p.num_players.unwrap_or(2);
            let seed = p.seed.unwrap_or(42);
            let level_id = p.level_id.unwrap_or_else(|| "floor_01_hub".to_string());
            let (_, fault_profile) =
                parse_fault_profile(p.profile.as_deref().unwrap_or("lan_clean"))?;
            let max_rb = p.max_rollback_ticks.unwrap_or(8);
            let delay = p.input_delay_ticks.unwrap_or(2);
            let sync_interval = p.sync_check_interval_ticks.unwrap_or(30);
            let max_stall = p.max_prediction_stall_ticks.unwrap_or(12);

            let (mesh, peers) = create_rollback_peers(
                &level_id,
                seed,
                num_players,
                fault_profile,
                max_rb,
                delay,
                sync_interval,
                max_stall,
            )?;

            let session_id = format!("net_{:04}", *next_seq);
            *next_seq = next_seq.saturating_add(1);
            let session = LocalNetSession {
                session_id: session_id.clone(),
                num_players,
                seed,
                level_id,
                fault_profile,
                mesh,
                peers,
            };
            let res = snapshot_net_session(&session, "active", Vec::new());
            net_sessions.insert(session_id, session);
            Ok(res)
        }
        NetSessionAction::Step => {
            let sid = p.session_id.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params("net.session `step` requires `session_id`")
            })?;
            let session = net_sessions.get_mut(sid).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown net session_id `{sid}`"))
            })?;
            let count = p.ticks.unwrap_or(1).max(1);
            let mut events = Vec::new();
            for _ in 0..count {
                session.mesh.advance_tick();
                for (idx, peer) in session.peers.iter_mut().enumerate() {
                    let pid = idx as u8;
                    let input = p
                        .inputs
                        .iter()
                        .find(|f| f.player_id == pid)
                        .copied()
                        .unwrap_or_else(|| InputFrame::neutral(pid));
                    let emitted = peer
                        .advance_tick(input)
                        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
                    for ev in emitted {
                        events.push(convert_rollback_event(pid, &ev));
                    }
                }
            }
            Ok(snapshot_net_session(session, "active", events))
        }
        NetSessionAction::Inspect => {
            let sid = p.session_id.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params("net.session `inspect` requires `session_id`")
            })?;
            let session = net_sessions.get(sid).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown net session_id `{sid}`"))
            })?;
            Ok(snapshot_net_session(session, "active", Vec::new()))
        }
        NetSessionAction::Teardown => {
            let sid = p.session_id.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params("net.session `teardown` requires `session_id`")
            })?;
            let session = net_sessions.remove(sid).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown net session_id `{sid}`"))
            })?;
            Ok(snapshot_net_session(&session, "closed", Vec::new()))
        }
    }
}

fn snapshot_net_session(
    session: &LocalNetSession,
    status: &str,
    events: Vec<NetSessionEventView>,
) -> NetSessionResult {
    let peer_ticks: Vec<u64> = session.peers.iter().map(|p| p.tick().as_u64()).collect();
    let peer_hashes: Vec<String> = session
        .peers
        .iter()
        .map(|p| p.sim().last_hash().to_hex())
        .collect();
    let rollback_stats: Vec<RollbackStatsView> = session
        .peers
        .iter()
        .map(|p| RollbackStatsView::from(p.stats()))
        .collect();
    NetSessionResult {
        session_id: session.session_id.clone(),
        status: status.to_string(),
        tick: peer_ticks.first().copied().unwrap_or(0),
        peer_ticks,
        peer_hashes,
        num_players: session.num_players,
        fault_profile: session.fault_profile,
        rollback_stats,
        mesh_stats: SimFaultStatsView::from(session.mesh.stats()),
        events,
    }
}

fn convert_rollback_event(peer_id: u8, ev: &RollbackEvent) -> NetSessionEventView {
    match ev {
        RollbackEvent::RollbackExecuted {
            from_tick,
            to_tick,
            depth,
        } => NetSessionEventView {
            peer_id,
            kind: "rollback_executed".to_string(),
            tick: Some(*to_tick),
            detail: serde_json::json!({
                "from_tick": from_tick,
                "to_tick": to_tick,
                "depth": depth,
            }),
        },
        RollbackEvent::ChecksumOk { tick, hash } => NetSessionEventView {
            peer_id,
            kind: "checksum_ok".to_string(),
            tick: Some(*tick),
            detail: serde_json::json!({ "hash": hash.to_hex() }),
        },
        RollbackEvent::DesyncDetected {
            tick,
            local_hash,
            remote_hash,
            ..
        } => NetSessionEventView {
            peer_id,
            kind: "desync_detected".to_string(),
            tick: Some(*tick),
            detail: serde_json::json!({
                "local_hash": local_hash.to_hex(),
                "remote_hash": remote_hash.to_hex(),
            }),
        },
        RollbackEvent::PeerStalled {
            player_id,
            missing_ticks,
        } => NetSessionEventView {
            peer_id,
            kind: "peer_stalled".to_string(),
            tick: None,
            detail: serde_json::json!({
                "player_id": player_id,
                "missing_ticks": missing_ticks,
            }),
        },
        RollbackEvent::PeerReconnected { player_id } => NetSessionEventView {
            peer_id,
            kind: "peer_reconnected".to_string(),
            tick: None,
            detail: serde_json::json!({ "player_id": player_id }),
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_rollback_peers(
    level_id: &str,
    seed: u64,
    num_players: u8,
    fault_profile: FaultProfile,
    max_rollback_ticks: u32,
    input_delay_ticks: u32,
    sync_check_interval_ticks: u32,
    max_prediction_stall_ticks: u32,
) -> Result<
    (
        SimFaultMesh,
        Vec<RollbackSession<SimWorld, SimFaultTransport>>,
    ),
    ProtocolError,
> {
    let sample_cfg = RollbackConfig {
        num_players,
        local_player_id: 0,
        max_rollback_ticks,
        input_delay_ticks,
        sync_check_interval_ticks,
        max_prediction_stall_ticks,
        ..RollbackConfig::default()
    };
    sample_cfg
        .validate()
        .map_err(|e| ProtocolError::invalid_params(e.to_string()))?;

    let mesh = SimFaultMesh::new(num_players, seed, fault_profile)
        .map_err(|e| ProtocolError::invalid_params(e.to_string()))?;
    let max_retained = usize::try_from(max_prediction_stall_ticks)
        .unwrap_or(16)
        .saturating_add(16)
        .max(64);

    let mut peers = Vec::with_capacity(usize::from(num_players));
    for pid in 0..num_players {
        let sim = build_blueprint_sim(level_id, seed, 1, max_retained)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
        let spec_hash = sim.project().spec_hash.to_hex();
        let transport = mesh
            .create_transport(pid)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let cfg = RollbackConfig {
            local_player_id: pid,
            ..sample_cfg.clone()
        };
        let session = RollbackSession::new(sim, transport, cfg)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?
            .with_seed(seed)
            .with_spec_hash(spec_hash)
            .with_fault_profile(fault_profile);
        peers.push(session);
    }
    Ok((mesh, peers))
}

pub(super) fn parse_fault_profile(
    name: &str,
) -> Result<(&'static str, FaultProfile), ProtocolError> {
    match name.trim().to_ascii_lowercase().as_str() {
        "perfect" => Ok(("perfect", FaultProfile::perfect())),
        "lan_clean" | "lan-clean" | "lan" => Ok(("lan_clean", FaultProfile::lan_clean())),
        "broadband_jitter" | "broadband-jitter" | "broadband" => {
            Ok(("broadband_jitter", FaultProfile::broadband_jitter()))
        }
        "mobile_poor" | "mobile-poor" | "mobile" => {
            Ok(("mobile_poor", FaultProfile::mobile_poor()))
        }
        other => Err(ProtocolError::invalid_params(format!(
            "unknown fault profile `{other}` (expected perfect|lan_clean|broadband_jitter|mobile_poor)"
        ))),
    }
}
