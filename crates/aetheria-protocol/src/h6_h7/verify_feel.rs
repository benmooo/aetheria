//! `verify.feel` handler (`aetheria_verify::feel`).

use aetheria_verify::feel::{
    FeelBands, FeelConfig, FeelReport, evaluate_default_roguelike_feel, evaluate_project_feel,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ProtocolError};

use super::resolve_optional_disk_root;

/// Params for `verify.feel`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFeelParams {
    /// Project directory (`games/crypt_roguelike`, `games/skybound_platformer`) or `"embedded://blueprint"`.
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional explicit level ID override.
    #[serde(default)]
    pub level_id: Option<String>,
    /// Deterministic base seed.
    #[serde(default)]
    pub base_seed: Option<u64>,
    /// Number of deterministic seeds to evaluate.
    #[serde(default)]
    pub seed_count: Option<u32>,
    /// Maximum ticks simulated per seed.
    #[serde(default)]
    pub max_ticks: Option<u64>,
    /// Optional explicit healthy bands overriding `invariants/feel.toml`.
    #[serde(default)]
    pub bands_override: Option<FeelBands>,
}

pub fn handle_verify_feel(p: VerifyFeelParams) -> Result<FeelReport, ProtocolError> {
    let mut cfg = FeelConfig::default();
    if let Some(level) = p.level_id {
        cfg.level_id = Some(level);
    }
    if let Some(seed) = p.base_seed {
        cfg.base_seed = seed;
    }
    if let Some(count) = p.seed_count {
        cfg.seed_count = count;
    }
    if let Some(ticks) = p.max_ticks {
        cfg.max_ticks = ticks;
    }
    if let Some(bands) = p.bands_override {
        cfg.bands_override = Some(bands);
    }

    match resolve_optional_disk_root(p.project_path.as_deref())? {
        Some(root) => evaluate_project_feel(&root, &cfg)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string())),
        None => evaluate_default_roguelike_feel(&cfg)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string())),
    }
}
