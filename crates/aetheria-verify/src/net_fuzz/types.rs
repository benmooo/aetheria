use std::collections::BTreeMap;
use std::fmt;

use aetheria_net::{
    FaultProfile, MAX_PLAYERS, MIN_PLAYERS, NetReproBundle, NetReproRollbackConfig, RollbackConfig,
    SimFaultStats,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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

/// Configuration for multi-peer `SimFaultMesh` + `RollbackSession` fuzzing.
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

/// Aggregate result emitted by [`super::run_net_fuzz`] and `verify.net_fuzz`.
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
    /// Aggregate deterministic fault-injection statistics from `SimFaultMesh`.
    pub fault_stats: SimFaultStats,
    /// Detected desyncs or stalls, each paired with its minimized [`NetReproBundle`].
    pub desyncs: Vec<NetFuzzDesync>,
    /// File paths written for minimized `*.netrepro.json` bundles, if persisted to disk.
    pub repro_paths: Vec<String>,
}

/// Outcome returned by [`super::minimize_net_repro_bundle`].
#[derive(Clone, Debug, PartialEq)]
pub struct NetReproMinimization {
    /// Minimized, canonical `*.netrepro.json` bundle.
    pub bundle: NetReproBundle,
    /// Total replay evaluations consumed during minimization.
    pub attempts: usize,
    /// Whether the final minimized bundle reproduced the failure offline.
    pub repro_verified: bool,
}
