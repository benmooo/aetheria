//! Error types with stable diagnostic codes for `aetheria-verify`.

use thiserror::Error;

/// Error returned by static validators, reachability solvers, or parallel playtests.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum VerifyError {
    /// Level reachability solver exceeded its state or key/switch ceiling.
    #[error("ERR_SOLVER_LIMIT: {0}")]
    SolverLimit(String),

    /// Invalid configuration or malformed input passed to a verifier entrypoint.
    #[error("ERR_INVALID_ARGS: {0}")]
    InvalidArgs(String),

    /// Parallel playtest thread-pool creation or execution failed.
    #[error("ERR_PLAYTEST_FAILED: {0}")]
    PlaytestFailed(String),

    /// Serialization failure.
    #[error("ERR_SERIALIZATION: {0}")]
    Json(String),
}

impl VerifyError {
    /// Returns the canonical machine-readable error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::SolverLimit(_) => "ERR_SOLVER_LIMIT",
            Self::InvalidArgs(_) => "ERR_INVALID_ARGS",
            Self::PlaytestFailed(_) => "ERR_PLAYTEST_FAILED",
            Self::Json(_) => "ERR_SERIALIZATION",
        }
    }
}
