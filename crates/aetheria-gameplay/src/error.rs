//! Error types shared across `aetheria-gameplay` modules.

use thiserror::Error;

/// Errors returned by `aetheria-gameplay` validation, runtime, and module helpers.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum GameplayError {
    /// A configuration field failed finite-float or range validation.
    #[error("invalid gameplay config for `{field}`: {reason}")]
    InvalidConfig {
        /// Dotted configuration field name.
        field: String,
        /// Human-readable reason.
        reason: String,
    },
    /// A loot table failed basis-point weight validation (`sum == 10000`).
    #[error("invalid loot table `{table_id}`: {reason}")]
    InvalidLootTable {
        /// Loot table identifier.
        table_id: String,
        /// Human-readable reason.
        reason: String,
    },
    /// An inventory operation violated slot, stack, or balance constraints.
    #[error("inventory error: {0}")]
    Inventory(String),
    /// A world-flow transition, gate, checkpoint, or dialogue operation failed.
    #[error("world flow error: {0}")]
    WorldFlow(String),
    /// Snapshot encode/decode failed (`postcard`).
    #[error("gameplay snapshot error: {0}")]
    Snapshot(String),
    /// Underlying ECS error.
    #[error("ecs error: {0}")]
    Ecs(#[from] aetheria_ecs::EcsError),
    /// Underlying physics error.
    #[error("physics error: {0}")]
    Physics(#[from] aetheria_physics::PhysicsError),
}

/// Returns a validated finite `f32`, or [`GameplayError::InvalidConfig`] if non-finite.
pub(crate) fn ensure_finite(value: f32, field: &str) -> Result<f32, GameplayError> {
    if value.is_finite() {
        Ok(aetheria_math::canonicalize_f32(value))
    } else {
        Err(GameplayError::InvalidConfig {
            field: field.to_string(),
            reason: "must be finite".to_string(),
        })
    }
}

/// Returns `Ok(())` when `value` is finite and `>= 0.0`.
pub(crate) fn ensure_non_negative(value: f32, field: &str) -> Result<(), GameplayError> {
    let v = ensure_finite(value, field)?;
    if v < 0.0 {
        return Err(GameplayError::InvalidConfig {
            field: field.to_string(),
            reason: "must be >= 0.0".to_string(),
        });
    }
    Ok(())
}

/// Returns `Ok(())` when `value` is finite and `> 0.0`.
pub(crate) fn ensure_positive(value: f32, field: &str) -> Result<(), GameplayError> {
    let v = ensure_finite(value, field)?;
    if v <= 0.0 {
        return Err(GameplayError::InvalidConfig {
            field: field.to_string(),
            reason: "must be > 0.0".to_string(),
        });
    }
    Ok(())
}
