//! Capability scopes gating command execution across CLI, daemon, and MCP.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;

/// Coarse authorization scope required by each command (`ADR-0004` §5).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    /// Inspect world state, schemas, digests, frames, and replay metadata.
    Read,
    /// Load/unload worlds, step/run/rewind simulations, spawn/patch entities, reload specs.
    Mutate,
    /// Run invariant checks, static reachability solvers, playtest sweeps, and minimization.
    Verify,
    /// Export binary snapshots, replays, playable slices, and A/B reports.
    Export,
    /// Privileged operations such as hot-reloading Tier-2 Wasm modules (`script.reload`).
    Admin,
}

impl Capability {
    /// All capability variants in canonical order.
    pub const ALL: &'static [Self] = &[
        Self::Read,
        Self::Mutate,
        Self::Verify,
        Self::Export,
        Self::Admin,
    ];

    /// Canonical lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Mutate => "mutate",
            Self::Verify => "verify",
            Self::Export => "export",
            Self::Admin => "admin",
        }
    }

    /// Parses a lowercase capability name.
    #[must_use]
    pub fn parse_str(s: &str) -> Option<Self> {
        match s.trim() {
            "read" => Some(Self::Read),
            "mutate" => Some(Self::Mutate),
            "verify" => Some(Self::Verify),
            "export" => Some(Self::Export),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// Deterministic set of granted [`Capability`] scopes.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CapabilitySet {
    scopes: BTreeSet<Capability>,
}

impl CapabilitySet {
    /// Grants all 5 capabilities (default for local CLI/trusted sessions).
    #[must_use]
    pub fn all() -> Self {
        Self {
            scopes: Capability::ALL.iter().copied().collect(),
        }
    }

    /// Grants strictly [`Capability::Read`].
    #[must_use]
    pub fn read_only() -> Self {
        let mut scopes = BTreeSet::new();
        scopes.insert(Capability::Read);
        Self { scopes }
    }

    /// Builds a capability set from an iterator of scopes.
    #[must_use]
    pub fn from_iter_caps<I: IntoIterator<Item = Capability>>(caps: I) -> Self {
        Self {
            scopes: caps.into_iter().collect(),
        }
    }

    /// Parses a comma-separated capability list (e.g., `"read,verify"`).
    pub fn parse_csv(csv: &str) -> Result<Self, ProtocolError> {
        let mut scopes = BTreeSet::new();
        for part in csv.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let cap = Capability::parse_str(trimmed).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown capability scope `{trimmed}`"))
            })?;
            scopes.insert(cap);
        }
        Ok(Self { scopes })
    }

    /// Grants an additional capability.
    pub fn grant(&mut self, cap: Capability) {
        self.scopes.insert(cap);
    }

    /// Returns `true` when `cap` is granted.
    #[must_use]
    pub fn has(&self, cap: Capability) -> bool {
        self.scopes.contains(&cap)
    }

    /// Checks that `cap` is granted for `method`, returning `ERR_CAPABILITY_DENIED` otherwise.
    pub fn require(&self, cap: Capability, method: &str) -> Result<(), ProtocolError> {
        if self.has(cap) {
            Ok(())
        } else {
            Err(ProtocolError::capability_denied(cap.as_str(), method))
        }
    }

    /// Lists granted scopes in canonical order.
    #[must_use]
    pub fn list(&self) -> Vec<Capability> {
        self.scopes.iter().copied().collect()
    }
}
