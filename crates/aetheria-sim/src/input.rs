//! Quantized input frames, sparse `InputScript`, and canonical `.replay.json` logs.

use std::collections::BTreeMap;

use aetheria_ecs::canonicalize_json;
use aetheria_math::{TICK_HZ, Tick};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SimError;

/// Primary weapon / attack button bitflag.
pub const BUTTON_PRIMARY: u16 = 0x0001;
/// Secondary / charged skill button bitflag.
pub const BUTTON_SECONDARY: u16 = 0x0002;
/// Dash button bitflag (grants i-frames while colliding with walls).
pub const BUTTON_DASH: u16 = 0x0004;
/// Interact button bitflag (open doors, chests, switches).
pub const BUTTON_INTERACT: u16 = 0x0008;
/// Use active consumable item button bitflag.
pub const BUTTON_USE_ITEM: u16 = 0x0010;

/// Current `.replay.json` format version.
pub const REPLAY_FORMAT_VERSION: u16 = 1;

/// Quantized, platform-independent player input frame (`docs/specs/blueprint-roguelike.md` §2).
#[repr(C)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub struct InputFrame {
    /// Zero-based player index.
    pub player_id: u8,
    /// Horizontal movement axis clamped to `-1..=1`.
    pub move_x: i8,
    /// Vertical movement axis clamped to `-1..=1` (Y-down: `+1` = South).
    pub move_y: i8,
    /// Fixed-point unit aim vector X (`-32767..=32767`).
    pub aim_x: i16,
    /// Fixed-point unit aim vector Y (`-32767..=32767`).
    pub aim_y: i16,
    /// Action button bitflags (`BUTTON_*`).
    pub buttons: u16,
}

impl InputFrame {
    /// Constructs a new quantized input frame with movement axes clamped to `-1..=1`.
    #[inline]
    pub const fn new(
        player_id: u8,
        move_x: i8,
        move_y: i8,
        aim_x: i16,
        aim_y: i16,
        buttons: u16,
    ) -> Self {
        Self {
            player_id,
            move_x: clamp_axis(move_x),
            move_y: clamp_axis(move_y),
            aim_x: clamp_aim(aim_x),
            aim_y: clamp_aim(aim_y),
            buttons,
        }
    }

    /// Returns a neutral (no movement, no buttons) frame for `player_id`.
    #[inline]
    pub const fn neutral(player_id: u8) -> Self {
        Self {
            player_id,
            move_x: 0,
            move_y: 0,
            aim_x: 0,
            aim_y: 0,
            buttons: 0,
        }
    }

    /// Returns a copy with `move_x`/`move_y` clamped to `-1..=1` and `aim_*` to `-32767..=32767`.
    #[inline]
    pub const fn clamped(self) -> Self {
        Self {
            player_id: self.player_id,
            move_x: clamp_axis(self.move_x),
            move_y: clamp_axis(self.move_y),
            aim_x: clamp_aim(self.aim_x),
            aim_y: clamp_aim(self.aim_y),
            buttons: self.buttons,
        }
    }

    /// Returns `true` if all bits in `flag` are set.
    #[inline]
    pub const fn has_button(self, flag: u16) -> bool {
        (self.buttons & flag) == flag
    }

    /// Returns `true` if [`BUTTON_PRIMARY`] is pressed.
    #[inline]
    pub const fn is_primary(self) -> bool {
        self.has_button(BUTTON_PRIMARY)
    }

    /// Returns `true` if [`BUTTON_SECONDARY`] is pressed.
    #[inline]
    pub const fn is_secondary(self) -> bool {
        self.has_button(BUTTON_SECONDARY)
    }

    /// Returns `true` if [`BUTTON_DASH`] is pressed.
    #[inline]
    pub const fn is_dash(self) -> bool {
        self.has_button(BUTTON_DASH)
    }

    /// Returns `true` if [`BUTTON_INTERACT`] is pressed.
    #[inline]
    pub const fn is_interact(self) -> bool {
        self.has_button(BUTTON_INTERACT)
    }

    /// Returns `true` if [`BUTTON_USE_ITEM`] is pressed.
    #[inline]
    pub const fn is_use_item(self) -> bool {
        self.has_button(BUTTON_USE_ITEM)
    }
}

#[inline]
const fn clamp_axis(v: i8) -> i8 {
    if v < -1 {
        -1
    } else if v > 1 {
        1
    } else {
        v
    }
}

#[inline]
const fn clamp_aim(v: i16) -> i16 {
    if v < -32767 { -32767 } else { v }
}

/// Controls how omitted ticks in a sparse [`InputScript`] are filled.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum HoldMode {
    /// Hold the most recent input frame at or before the current tick (default).
    #[default]
    HoldLast,
    /// Omitted ticks emit no input frames (neutral).
    Neutral,
}

/// Sparse tick-indexed input script (`BTreeMap<Tick, Vec<InputFrame>>`).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InputScript {
    /// How omitted ticks behave between explicit entries.
    pub hold_mode: HoldMode,
    /// Sparse frame lists keyed by tick; each entry is kept sorted by `player_id`.
    pub frames: BTreeMap<Tick, Vec<InputFrame>>,
}

impl InputScript {
    /// Creates an empty [`InputScript`] with [`HoldMode::HoldLast`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty [`InputScript`] with the given [`HoldMode`].
    #[must_use]
    pub fn with_hold_mode(hold_mode: HoldMode) -> Self {
        Self {
            hold_mode,
            frames: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a single clamped frame for its `player_id` at `tick`.
    pub fn set_frame(&mut self, tick: Tick, frame: InputFrame) {
        let clamped = frame.clamped();
        let entry = self.frames.entry(tick).or_default();
        if let Some(existing) = entry.iter_mut().find(|f| f.player_id == clamped.player_id) {
            *existing = clamped;
        } else {
            entry.push(clamped);
            entry.sort_by_key(|f| f.player_id);
        }
    }

    /// Replaces all frames at `tick`, clamping and sorting by `player_id`.
    pub fn set_frames(&mut self, tick: Tick, frames: Vec<InputFrame>) {
        let mut normalized: Vec<InputFrame> = frames.into_iter().map(InputFrame::clamped).collect();
        normalized.sort_by_key(|f| f.player_id);
        normalized.dedup_by_key(|f| f.player_id);
        self.frames.insert(tick, normalized);
    }

    /// Resolves the input frames effective at `tick` under [`Self::hold_mode`].
    #[must_use]
    pub fn frames_at(&self, tick: Tick) -> Vec<InputFrame> {
        match self.hold_mode {
            HoldMode::Neutral => self.frames.get(&tick).cloned().unwrap_or_default(),
            HoldMode::HoldLast => self
                .frames
                .range(..=tick)
                .next_back()
                .map(|(_, list)| list.clone())
                .unwrap_or_default(),
        }
    }

    /// Constructs an [`InputScript`] from flat `.replay.json` input entries.
    #[must_use]
    pub fn from_replay_entries(entries: &[ReplayInputEntry], hold_mode: HoldMode) -> Self {
        let mut script = Self::with_hold_mode(hold_mode);
        for e in entries {
            script.set_frame(Tick::new(e.tick), e.to_frame());
        }
        script
    }

    /// Flattens this script into sorted [`ReplayInputEntry`] rows.
    #[must_use]
    pub fn to_replay_entries(&self) -> Vec<ReplayInputEntry> {
        let mut out = Vec::new();
        for (&tick, list) in &self.frames {
            for f in list {
                out.push(ReplayInputEntry::from_frame(tick, *f));
            }
        }
        out
    }
}

/// Flat sparse input row matching `docs/specs/file-formats.md` §8.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayInputEntry {
    /// Simulation tick when this input takes effect.
    pub tick: u64,
    /// Zero-based player index.
    pub player_id: u8,
    /// Horizontal movement axis (`-1..=1`).
    pub move_x: i8,
    /// Vertical movement axis (`-1..=1`).
    pub move_y: i8,
    /// Fixed-point unit aim vector X (`-32767..=32767`).
    pub aim_x: i16,
    /// Fixed-point unit aim vector Y (`-32767..=32767`).
    pub aim_y: i16,
    /// Action button bitflags (`BUTTON_*`).
    pub buttons: u16,
}

impl ReplayInputEntry {
    /// Converts a `(tick, InputFrame)` pair into a replay entry.
    #[inline]
    pub const fn from_frame(tick: Tick, frame: InputFrame) -> Self {
        let f = frame.clamped();
        Self {
            tick: tick.as_u64(),
            player_id: f.player_id,
            move_x: f.move_x,
            move_y: f.move_y,
            aim_x: f.aim_x,
            aim_y: f.aim_y,
            buttons: f.buttons,
        }
    }

    /// Converts this entry into a clamped [`InputFrame`].
    #[inline]
    pub const fn to_frame(self) -> InputFrame {
        InputFrame::new(
            self.player_id,
            self.move_x,
            self.move_y,
            self.aim_x,
            self.aim_y,
            self.buttons,
        )
    }
}

/// Expected checkpoint `BLAKE3` digest recorded in a `.replay.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayCheckpoint {
    /// Simulation tick of the checkpoint.
    pub tick: u64,
    /// Lowercase hexadecimal 64-char `BLAKE3` digest.
    pub hash: String,
}

/// Canonical `.replay.json` log (`docs/specs/file-formats.md` §8).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayLog {
    /// Replay schema format version.
    pub format_version: u16,
    /// Engine version string (e.g., `"0.1.0"`).
    pub engine_version: String,
    /// Blueprint identifier and version (e.g., `"aetheria-blueprint@0.1"`).
    pub blueprint: String,
    /// `BLAKE3` hex digest over compiled TOML specs (`CompiledProject::spec_hash`).
    pub spec_hash: String,
    /// Active script module `BLAKE3` hex digests keyed by module ID.
    #[serde(default)]
    pub script_hashes: BTreeMap<String, String>,
    /// Starting level identifier.
    pub level_id: String,
    /// Deterministic world RNG seed.
    pub seed: u64,
    /// Fixed simulation tick rate (Hz).
    pub tick_hz: u32,
    /// Total number of ticks executed in this replay.
    pub total_ticks: u64,
    /// Sparse hold behavior (`HoldLast` by default).
    #[serde(default)]
    pub hold_mode: HoldMode,
    /// Sparse input rows sorted by `(tick, player_id)`.
    pub inputs: Vec<ReplayInputEntry>,
    /// Expected checkpoint hashes verified during replay.
    pub expected_checkpoints: Vec<ReplayCheckpoint>,
    /// Rule IDs of expected invariant violations (empty for clean regression runs).
    #[serde(default)]
    pub expected_violations: Vec<String>,
}

impl Default for ReplayLog {
    fn default() -> Self {
        Self {
            format_version: REPLAY_FORMAT_VERSION,
            engine_version: env!("CARGO_PKG_VERSION").to_string(),
            blueprint: "aetheria-blueprint@0.1".to_string(),
            spec_hash: String::new(),
            script_hashes: BTreeMap::new(),
            level_id: String::new(),
            seed: 0,
            tick_hz: TICK_HZ,
            total_ticks: 0,
            hold_mode: HoldMode::HoldLast,
            inputs: Vec::new(),
            expected_checkpoints: Vec::new(),
            expected_violations: Vec::new(),
        }
    }
}

impl ReplayLog {
    /// Builds an [`InputScript`] from this replay's sparse input entries.
    #[must_use]
    pub fn to_input_script(&self) -> InputScript {
        InputScript::from_replay_entries(&self.inputs, self.hold_mode)
    }

    /// Serializes this replay log to canonical key-sorted pretty JSON.
    pub fn to_canonical_json(&self) -> Result<String, SimError> {
        let value =
            serde_json::to_value(self).map_err(|err| SimError::InvalidReplay(err.to_string()))?;
        let canonical = canonicalize_json(&value);
        serde_json::to_string_pretty(&canonical)
            .map_err(|err| SimError::InvalidReplay(err.to_string()))
    }

    /// Deserializes a replay log from JSON text and checks basic format fields.
    pub fn from_json(text: &str) -> Result<Self, SimError> {
        let log: Self =
            serde_json::from_str(text).map_err(|err| SimError::InvalidReplay(err.to_string()))?;
        if log.format_version != REPLAY_FORMAT_VERSION {
            return Err(SimError::InvalidReplay(format!(
                "unsupported replay format_version {} (expected {REPLAY_FORMAT_VERSION})",
                log.format_version
            )));
        }
        Ok(log)
    }
}
