//! Quantized input frames, sparse `InputScript`, and canonical `.replay.json` logs.

mod frames;
mod replay;

pub use frames::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, HoldMode,
    InputFrame, InputFrameV2,
};
pub use replay::{
    InputScript, REPLAY_FORMAT_VERSION, REPLAY_FORMAT_VERSION_V2, ReplayCheckpoint,
    ReplayInputEntry, ReplayInputEntryV2, ReplayLog, ReplayLogV2,
};
