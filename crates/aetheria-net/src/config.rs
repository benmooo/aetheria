//! Configuration types for rollback sessions and deterministic fault injection.

use aetheria_math::canonicalize_f64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::NetError;

/// Minimum supported player count in a rollback session (ADR-0012 §2.2).
pub const MIN_PLAYERS: u8 = 2;
/// Maximum supported player count in a rollback session (ADR-0012 §2.2).
pub const MAX_PLAYERS: u8 = 4;

/// Core rollback session configuration (ADR-0012 §2.2).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RollbackConfig {
    /// Number of participating players (`2..=4`).
    pub num_players: u8,
    /// Local player index (`0..num_players`).
    pub local_player_id: u8,
    /// Target maximum rollback window in ticks (default: `8`, ~133 ms @ 60 Hz).
    pub max_rollback_ticks: u32,
    /// Fixed local input delay in ticks (default: `2`, ~33 ms @ 60 Hz).
    pub input_delay_ticks: u32,
    /// Number of trailing input frames resent in each redundant packet (default: `4`).
    pub input_redundancy_frames: u8,
    /// Interval in ticks between `BLAKE3` state checksum exchanges (default: `30`).
    pub sync_check_interval_ticks: u32,
    /// Pause simulation advancement if a remote peer lags past this many ticks (default: `12`).
    pub max_prediction_stall_ticks: u32,
}

impl Default for RollbackConfig {
    fn default() -> Self {
        Self {
            num_players: 2,
            local_player_id: 0,
            max_rollback_ticks: 8,
            input_delay_ticks: 2,
            input_redundancy_frames: 4,
            sync_check_interval_ticks: 30,
            max_prediction_stall_ticks: 12,
        }
    }
}

impl RollbackConfig {
    /// Creates a default config tailored for `num_players` and `local_player_id`.
    #[must_use]
    pub fn for_peer(num_players: u8, local_player_id: u8) -> Self {
        Self {
            num_players,
            local_player_id,
            ..Self::default()
        }
    }

    /// Validates all rollback configuration bounds.
    pub fn validate(&self) -> Result<(), NetError> {
        if !(MIN_PLAYERS..=MAX_PLAYERS).contains(&self.num_players) {
            return Err(NetError::InvalidConfig(format!(
                "num_players must be in {MIN_PLAYERS}..={MAX_PLAYERS}, got {}",
                self.num_players
            )));
        }
        if self.local_player_id >= self.num_players {
            return Err(NetError::InvalidPeer {
                peer_id: self.local_player_id,
                num_players: self.num_players,
            });
        }
        if self.max_rollback_ticks == 0 {
            return Err(NetError::InvalidConfig(
                "max_rollback_ticks must be >= 1".to_string(),
            ));
        }
        if self.input_redundancy_frames == 0 {
            return Err(NetError::InvalidConfig(
                "input_redundancy_frames must be >= 1".to_string(),
            ));
        }
        if self.sync_check_interval_ticks == 0 {
            return Err(NetError::InvalidConfig(
                "sync_check_interval_ticks must be >= 1".to_string(),
            ));
        }
        if self.max_prediction_stall_ticks == 0 {
            return Err(NetError::InvalidConfig(
                "max_prediction_stall_ticks must be >= 1".to_string(),
            ));
        }
        Ok(())
    }

    /// Extracts the compact subset persisted in `*.netrepro.json`.
    #[must_use]
    pub const fn to_repro_config(&self) -> NetReproRollbackConfig {
        NetReproRollbackConfig {
            max_rollback_ticks: self.max_rollback_ticks,
            input_delay_ticks: self.input_delay_ticks,
            sync_check_interval_ticks: self.sync_check_interval_ticks,
        }
    }
}

/// Compact rollback configuration block embedded in `*.netrepro.json`
/// (`docs/specs/horizons-4-to-7-execution-spec.md` §2.6).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetReproRollbackConfig {
    /// Target maximum rollback window in ticks.
    pub max_rollback_ticks: u32,
    /// Fixed local input delay in ticks.
    pub input_delay_ticks: u32,
    /// Interval in ticks between checksum exchanges.
    pub sync_check_interval_ticks: u32,
}

impl Default for NetReproRollbackConfig {
    fn default() -> Self {
        RollbackConfig::default().to_repro_config()
    }
}

impl NetReproRollbackConfig {
    /// Expands this compact repro block into a full [`RollbackConfig`] for a specific peer.
    #[must_use]
    pub fn to_rollback_config(self, num_players: u8, local_player_id: u8) -> RollbackConfig {
        RollbackConfig {
            num_players,
            local_player_id,
            max_rollback_ticks: self.max_rollback_ticks,
            input_delay_ticks: self.input_delay_ticks,
            sync_check_interval_ticks: self.sync_check_interval_ticks,
            ..RollbackConfig::default()
        }
    }
}

/// Deterministic fault-injection parameters for [`crate::SimFaultTransport`]
/// and `*.netrepro.json` (`docs/specs/horizons-4-to-7-execution-spec.md` §2.6).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaultProfile {
    /// Mean round-trip time in milliseconds.
    pub rtt_ms: u32,
    /// Symmetric per-packet jitter bound (`±jitter_ms`) in milliseconds.
    pub jitter_ms: u32,
    /// Packet drop probability percentage (`0.0..=100.0`).
    pub drop_pct: f64,
    /// Packet reorder probability percentage (`0.0..=100.0`).
    pub reorder_pct: f64,
    /// Packet duplication probability percentage (`0.0..=100.0`).
    pub duplicate_pct: f64,
}

impl Default for FaultProfile {
    fn default() -> Self {
        Self::lan_clean()
    }
}

impl FaultProfile {
    /// Zero-fault, zero-latency profile for unit tests and baseline parity checks.
    #[must_use]
    pub const fn perfect() -> Self {
        Self {
            rtt_ms: 0,
            jitter_ms: 0,
            drop_pct: 0.0,
            reorder_pct: 0.0,
            duplicate_pct: 0.0,
        }
    }

    /// Clean LAN preset (`4 ms` RTT, `±1 ms` jitter, `0%` loss/reorder/dup).
    #[must_use]
    pub const fn lan_clean() -> Self {
        Self {
            rtt_ms: 4,
            jitter_ms: 1,
            drop_pct: 0.0,
            reorder_pct: 0.0,
            duplicate_pct: 0.0,
        }
    }

    /// Broadband preset (`60 ms` RTT, `±12 ms` jitter, `1%` loss, `0.5%` reorder, `0.5%` dup).
    #[must_use]
    pub const fn broadband_jitter() -> Self {
        Self {
            rtt_ms: 60,
            jitter_ms: 12,
            drop_pct: 1.0,
            reorder_pct: 0.5,
            duplicate_pct: 0.5,
        }
    }

    /// Adversarial mobile preset from ADR-0012 §3:
    /// `150 ms` RTT, `±30 ms` jitter, `5%` loss, `2%` reorder, `1%` duplicate.
    #[must_use]
    pub const fn mobile_poor() -> Self {
        Self {
            rtt_ms: 150,
            jitter_ms: 30,
            drop_pct: 5.0,
            reorder_pct: 2.0,
            duplicate_pct: 1.0,
        }
    }

    /// Canonicalizes floating-point percentages (`-0.0` -> `+0.0`).
    #[must_use]
    pub fn canonicalized(self) -> Self {
        Self {
            rtt_ms: self.rtt_ms,
            jitter_ms: self.jitter_ms,
            drop_pct: canonicalize_f64(self.drop_pct),
            reorder_pct: canonicalize_f64(self.reorder_pct),
            duplicate_pct: canonicalize_f64(self.duplicate_pct),
        }
    }

    /// Validates that probabilities are finite and within `0.0..=100.0`.
    pub fn validate(&self) -> Result<(), NetError> {
        for (name, pct) in [
            ("drop_pct", self.drop_pct),
            ("reorder_pct", self.reorder_pct),
            ("duplicate_pct", self.duplicate_pct),
        ] {
            if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
                return Err(NetError::InvalidConfig(format!(
                    "{name} must be finite and in 0.0..=100.0, got {pct}"
                )));
            }
        }
        Ok(())
    }

    /// Converts a percentage (`0.0..=100.0`) to deterministic parts-per-million (`0..=1_000_000`).
    #[inline]
    pub(crate) fn pct_to_ppm(pct: f64) -> u32 {
        let clamped = canonicalize_f64(pct).clamp(0.0, 100.0);
        (clamped * 10_000.0 + 0.5) as u32
    }
}
