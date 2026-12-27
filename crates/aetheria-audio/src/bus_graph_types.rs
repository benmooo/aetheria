//! Public descriptor and error types for [`crate::bus_graph::AudioBusGraph`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Validation and routing errors returned by [`crate::bus_graph::AudioBusGraph`].
#[derive(Clone, Debug, PartialEq, Error)]
pub enum AudioBusGraphError {
    /// Bus identifier is empty or whitespace-only.
    #[error("invalid audio bus name `{0}`")]
    InvalidBusName(String),
    /// A bus with the same identifier already exists in the graph.
    #[error("duplicate audio bus `{0}`")]
    DuplicateBus(String),
    /// Referenced bus identifier is not present in the graph.
    #[error("unknown audio bus `{0}`")]
    UnknownBus(String),
    /// Bus gain is non-finite or outside `0.0..=2.0`.
    #[error("invalid gain {gain} for audio bus `{bus}`")]
    InvalidGain {
        /// Bus whose gain failed validation.
        bus: String,
        /// Rejected gain value.
        gain: f32,
    },
    /// Auxiliary send gain is non-finite or outside `0.0..=2.0`.
    #[error("invalid send gain {gain} from `{from}` to `{target}`")]
    InvalidSendGain {
        /// Source bus owning the send.
        from: String,
        /// Destination auxiliary bus.
        target: String,
        /// Rejected send gain value.
        gain: f32,
    },
    /// A bus was configured as its own parent.
    #[error("audio bus `{0}` cannot route to itself")]
    SelfRoute(String),
    /// Parent routing contains a cycle.
    #[error("audio bus parent routing contains a cycle: {0:?}")]
    ParentCycle(Vec<String>),
    /// A bus was configured to send to itself.
    #[error("audio bus `{0}` cannot send to itself")]
    SelfSend(String),
    /// The same source/target send pair was declared more than once.
    #[error("duplicate send from `{from}` to `{target}`")]
    DuplicateSend {
        /// Source bus owning the send.
        from: String,
        /// Destination auxiliary bus.
        target: String,
    },
    /// A stereo input frame contained a non-finite sample.
    #[error("non-finite input sample on audio bus `{bus}`")]
    NonFiniteInput {
        /// Bus whose input frame was rejected.
        bus: String,
    },
    /// The graph has no unambiguous master/root output bus.
    #[error("audio bus graph has no unambiguous master bus")]
    MissingMaster,
}

/// Auxiliary send from one bus to another with a linear gain multiplier.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioBusSend {
    /// Destination auxiliary bus identifier.
    pub target: String,
    /// Linear send gain in `0.0..=2.0` applied to the source post-gain signal.
    pub gain: f32,
}

/// Single stereo bus node inside an [`crate::bus_graph::AudioBusGraph`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioBusNode {
    /// Linear bus gain in `0.0..=2.0`.
    pub gain: f32,
    /// Optional parent submix bus receiving this bus's post-gain signal.
    #[serde(default)]
    pub parent: Option<String>,
    /// Auxiliary sends copying the post-gain signal to other buses.
    #[serde(default)]
    pub sends: Vec<AudioBusSend>,
    /// Whether this bus (and anything routed through it) is silenced.
    #[serde(default)]
    pub muted: bool,
    /// Whether this bus is soloed.
    #[serde(default)]
    pub solo: bool,
}

impl AudioBusNode {
    /// Creates an unmuted, non-soloed node with no parent or sends.
    #[must_use]
    pub const fn new(gain: f32) -> Self {
        Self {
            gain,
            parent: None,
            sends: Vec::new(),
            muted: false,
            solo: false,
        }
    }
}

/// Deterministic summary of a validated [`crate::bus_graph::AudioBusGraph`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioBusGraphSummary {
    /// Total number of buses.
    pub bus_count: usize,
    /// Total number of auxiliary sends across all buses.
    pub send_count: usize,
    /// Stable FNV-1a hash of the canonical graph description.
    pub hash: u64,
    /// Deterministic mix order (children before parents, lexical tie-break).
    pub order: Vec<String>,
}
