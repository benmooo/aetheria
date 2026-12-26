//! `verify.net_fuzz` handler (multi-peer `SimFaultMesh` fuzz runner + `.netrepro.json`).

use std::path::{Path, PathBuf};

use aetheria_math::{StateHash, Tick};
use aetheria_net::{FaultProfile, NetReproBundle, RollbackEvent};
use aetheria_sim::InputFrame;
use aetheria_spec::ingest::write_file_atomic;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;

use super::asset_ingest::map_ingest_err;
use super::net_session::{SimFaultStatsView, create_rollback_peers, parse_fault_profile};
use super::resolve_optional_disk_root;

/// Params for `verify.net_fuzz`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyNetFuzzParams {
    /// Optional project directory (used as root for `repro_dir` sandboxing when non-embedded).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Blueprint level ID (default `"floor_01_hub"`).
    #[serde(default)]
    pub level_id: Option<String>,
    /// Number of peers (`2..=4`, default `2`).
    #[serde(default)]
    pub num_players: Option<u8>,
    /// Deterministic seed (default `424242`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Number of simulation steps per peer (default `600`).
    #[serde(default)]
    pub ticks: Option<u64>,
    /// Fault preset (`perfect`, `lan_clean`, `broadband_jitter`, `mobile_poor`; default `"mobile_poor"`).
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
    /// Optional tick on which to inject a synthetic 1-bit divergence on peer 1 (diagnostic self-test).
    #[serde(default)]
    pub inject_desync_tick: Option<u64>,
    /// Optional output directory for emitted `*.netrepro.json` bundles on mismatch.
    #[serde(default)]
    pub repro_dir: Option<String>,
}

/// Desync record returned by `verify.net_fuzz`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetFuzzDesync {
    /// Tick where mismatch was detected.
    pub tick: u64,
    /// Peer ID that detected the mismatch.
    pub peer_id: u8,
    /// Local peer state hash hex.
    pub local_hash: String,
    /// Remote peer state hash hex.
    pub remote_hash: String,
    /// Optional path written for the `.netrepro.json` bundle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repro_path: Option<String>,
}

/// Result for `verify.net_fuzz`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyNetFuzzResult {
    /// `true` iff zero desyncs occurred and all peers converged on identical final hashes.
    pub passed: bool,
    /// Preset name applied.
    pub profile: String,
    /// Exact fault profile parameters.
    pub fault_profile: FaultProfile,
    /// Number of peers simulated.
    pub num_players: u8,
    /// Deterministic seed.
    pub seed: u64,
    /// Simulation ticks requested per peer.
    pub ticks_per_peer: u64,
    /// Combined peer-ticks executed (`sum(peer.tick())`).
    pub peer_ticks: u64,
    /// Final state hash hex for each peer.
    pub final_hashes: Vec<String>,
    /// Total rollbacks executed across all peers.
    pub rollbacks_executed: u64,
    /// Deepest rollback across all peers.
    pub max_rollback_depth: u32,
    /// Total checksum confirmations across all peers.
    pub checksums_ok: u64,
    /// Cumulative fault-mesh packet statistics.
    pub mesh_stats: SimFaultStatsView,
    /// Any detected desyncs.
    pub desyncs: Vec<NetFuzzDesync>,
    /// Paths to emitted `.netrepro.json` files.
    pub repro_paths: Vec<String>,
}

pub fn handle_verify_net_fuzz(
    p: VerifyNetFuzzParams,
) -> Result<VerifyNetFuzzResult, ProtocolError> {
    let level_id = p.level_id.unwrap_or_else(|| "floor_01_hub".to_string());
    let num_players = p.num_players.unwrap_or(2);
    let seed = p.seed.unwrap_or(424_242);
    let ticks_per_peer = p.ticks.unwrap_or(600);
    let (profile_name, fault_profile) =
        parse_fault_profile(p.profile.as_deref().unwrap_or("mobile_poor"))?;
    let max_rb = p.max_rollback_ticks.unwrap_or(8);
    let delay = p.input_delay_ticks.unwrap_or(2);
    let sync_interval = p.sync_check_interval_ticks.unwrap_or(30);
    let max_stall = p.max_prediction_stall_ticks.unwrap_or(12);

    run_net_fuzz_impl(
        &level_id,
        seed,
        num_players,
        ticks_per_peer,
        profile_name,
        fault_profile,
        max_rb,
        delay,
        sync_interval,
        max_stall,
        p.inject_desync_tick,
        p.repro_dir.as_deref(),
        p.project_path.as_deref(),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_net_fuzz_impl(
    level_id: &str,
    seed: u64,
    num_players: u8,
    ticks_per_peer: u64,
    profile_name: &str,
    fault_profile: FaultProfile,
    max_rb: u32,
    delay: u32,
    sync_interval: u32,
    max_stall: u32,
    inject_desync_tick: Option<u64>,
    repro_dir: Option<&str>,
    project_path: Option<&str>,
) -> Result<VerifyNetFuzzResult, ProtocolError> {
    let (mesh, mut peers) = create_rollback_peers(
        level_id,
        seed,
        num_players,
        fault_profile,
        max_rb,
        delay,
        sync_interval,
        max_stall,
    )?;

    let mut desyncs = Vec::new();
    let mut repro_paths = Vec::new();
    let mut injected = false;

    for step_idx in 0..ticks_per_peer {
        mesh.advance_tick();
        if !injected
            && let Some(target_tick) = inject_desync_tick
            && step_idx == target_tick
            && peers.len() >= 2
        {
            // Deterministic 1-bit divergence on peer 1's first entity with Health for desync self-test.
            let target_eid = peers[1]
                .sim()
                .world()
                .alive_entities()
                .into_iter()
                .find(|&eid| {
                    peers[1]
                        .sim()
                        .world()
                        .get::<aetheria_blueprint::Health>(eid)
                        .is_some()
                });
            if let Some(eid) = target_eid
                && let Some(hp) = peers[1]
                    .sim_mut()
                    .world_mut()
                    .get_mut::<aetheria_blueprint::Health>(eid)
            {
                hp.hp_bp = hp.hp_bp.wrapping_sub(1);
            }
            injected = true;
        }

        for (idx, peer) in peers.iter_mut().enumerate() {
            let pid = idx as u8;
            let input = deterministic_fuzz_input(seed, step_idx, pid);
            let events = peer
                .advance_tick(input)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
            for ev in events {
                if let RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    repro_bundle,
                } = ev
                {
                    let repro_path = maybe_write_netrepro(
                        repro_dir,
                        project_path,
                        seed,
                        tick,
                        pid,
                        &repro_bundle,
                    )?;
                    if let Some(ref rp) = repro_path {
                        repro_paths.push(rp.clone());
                    }
                    desyncs.push(NetFuzzDesync {
                        tick,
                        peer_id: pid,
                        local_hash: local_hash.to_hex(),
                        remote_hash: remote_hash.to_hex(),
                        repro_path,
                    });
                }
            }
        }
    }

    // Drain in-flight packets & verify trailing checksums.
    let drain_steps = (u64::from(fault_profile.rtt_ms) / 16).saturating_add(16);
    for _ in 0..drain_steps {
        mesh.advance_tick();
        for (idx, peer) in peers.iter_mut().enumerate() {
            let pid = idx as u8;
            let events = peer
                .poll_network()
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
            for ev in events {
                if let RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    repro_bundle,
                } = ev
                {
                    let repro_path = maybe_write_netrepro(
                        repro_dir,
                        project_path,
                        seed,
                        tick,
                        pid,
                        &repro_bundle,
                    )?;
                    if let Some(ref rp) = repro_path {
                        repro_paths.push(rp.clone());
                    }
                    desyncs.push(NetFuzzDesync {
                        tick,
                        peer_id: pid,
                        local_hash: local_hash.to_hex(),
                        remote_hash: remote_hash.to_hex(),
                        repro_path,
                    });
                }
            }
        }
    }

    let final_hashes: Vec<String> = peers.iter().map(|p| p.sim().last_hash().to_hex()).collect();
    let peer_ticks: u64 = peers
        .iter()
        .map(|p| p.tick().as_u64())
        .fold(0u64, u64::saturating_add);
    let rollbacks_executed: u64 = peers
        .iter()
        .map(|p| p.stats().rollbacks_executed)
        .fold(0u64, u64::saturating_add);
    let max_rollback_depth = peers
        .iter()
        .map(|p| p.stats().max_rollback_depth)
        .max()
        .unwrap_or(0);
    let checksums_ok: u64 = peers
        .iter()
        .map(|p| p.stats().checksums_ok)
        .fold(0u64, u64::saturating_add);

    // Check confirmed frontier hash equality across all peers.
    let min_confirmed = peers
        .iter()
        .map(|p| p.confirmed_state_tick())
        .min()
        .unwrap_or(Tick::ZERO);
    let confirmed_hashes_match = {
        let mut ref_hash: Option<StateHash> = None;
        let mut ok = true;
        for peer in &peers {
            if let Some(h) = peer.hash_at(min_confirmed) {
                match ref_hash {
                    None => ref_hash = Some(h),
                    Some(expected) if expected != h => ok = false,
                    _ => {}
                }
            }
        }
        ok
    };

    Ok(VerifyNetFuzzResult {
        passed: desyncs.is_empty() && confirmed_hashes_match,
        profile: profile_name.to_string(),
        fault_profile,
        num_players,
        seed,
        ticks_per_peer,
        peer_ticks,
        final_hashes,
        rollbacks_executed,
        max_rollback_depth,
        checksums_ok,
        mesh_stats: SimFaultStatsView::from(mesh.stats()),
        desyncs,
        repro_paths,
    })
}

pub(super) fn deterministic_fuzz_input(seed: u64, tick: u64, player_id: u8) -> InputFrame {
    let mut x = seed
        .wrapping_add(tick.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(u64::from(player_id).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let move_x = ((x % 3) as i8) - 1;
    let move_y = (((x >> 8) % 3) as i8) - 1;
    let buttons = if (x >> 16) & 0xF == 0 { 1 } else { 0 };
    InputFrame {
        player_id,
        move_x,
        move_y,
        aim_x: 32767,
        aim_y: 0,
        buttons,
    }
}

fn maybe_write_netrepro(
    repro_dir: Option<&str>,
    project_path: Option<&str>,
    seed: u64,
    tick: u64,
    peer_id: u8,
    bundle: &NetReproBundle,
) -> Result<Option<String>, ProtocolError> {
    let Some(dir_str) = repro_dir else {
        return Ok(None);
    };
    let filename = format!("desync_seed{seed}_tick{tick}_p{peer_id}.netrepro.json");
    let json = serde_json::to_string_pretty(bundle)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;

    let (base_dir, rel_file) = if let Some(root) = resolve_optional_disk_root(project_path)? {
        let rel = if dir_str.ends_with('/') {
            format!("{dir_str}{filename}")
        } else {
            format!("{dir_str}/{filename}")
        };
        let _ = validate_scoped_path(&root, Path::new(&rel))?;
        (root, rel)
    } else {
        let dir = PathBuf::from(dir_str);
        std::fs::create_dir_all(&dir).map_err(|e| {
            ProtocolError::new(ErrorCode::ErrInternal, format!("create repro_dir: {e}"))
        })?;
        let canon = std::fs::canonicalize(&dir).map_err(|e| {
            ProtocolError::new(
                ErrorCode::ErrInternal,
                format!("canonicalize repro_dir: {e}"),
            )
        })?;
        (canon, filename)
    };

    let full = write_file_atomic(&base_dir, &rel_file, json.as_bytes()).map_err(map_ingest_err)?;
    Ok(Some(full.display().to_string()))
}
