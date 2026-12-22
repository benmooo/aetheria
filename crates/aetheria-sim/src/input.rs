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

/// Current legacy `.replay.json` format version (v1, `u16` buttons).
pub const REPLAY_FORMAT_VERSION: u16 = 1;

/// Horizon 4 generalized `.replay.json` format version (v2, `u32` action bits).
pub const REPLAY_FORMAT_VERSION_V2: u16 = 2;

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

    /// Losslessly widens this legacy v1 frame into an [`InputFrameV2`].
    #[inline]
    pub const fn to_v2(self) -> InputFrameV2 {
        InputFrameV2::from_v1(self)
    }

    /// Losslessly narrows an [`InputFrameV2`] into a legacy v1 frame when `action_bits <= u16::MAX`.
    #[inline]
    pub fn try_from_v2(frame: InputFrameV2) -> Result<Self, SimError> {
        frame.try_to_v1()
    }
}

/// Generalized quantized input frame with a 32-bit `input.toml` action mask (ADR-0009 §6.1).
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
pub struct InputFrameV2 {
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
    /// Action bitmask mapped from `input.toml` ActionMap (bits `0..32`).
    pub action_bits: u32,
}

impl InputFrameV2 {
    /// Constructs a new quantized v2 input frame with axes clamped to canonical bounds.
    #[inline]
    pub const fn new(
        player_id: u8,
        move_x: i8,
        move_y: i8,
        aim_x: i16,
        aim_y: i16,
        action_bits: u32,
    ) -> Self {
        Self {
            player_id,
            move_x: clamp_axis(move_x),
            move_y: clamp_axis(move_y),
            aim_x: clamp_aim(aim_x),
            aim_y: clamp_aim(aim_y),
            action_bits,
        }
    }

    /// Returns a neutral v2 frame for `player_id`.
    #[inline]
    pub const fn neutral(player_id: u8) -> Self {
        Self {
            player_id,
            move_x: 0,
            move_y: 0,
            aim_x: 0,
            aim_y: 0,
            action_bits: 0,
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
            action_bits: self.action_bits,
        }
    }

    /// Returns `true` if `bit` (`0..32`) is set in `action_bits`.
    #[inline]
    pub const fn has_action(self, bit: u8) -> bool {
        if bit >= 32 {
            false
        } else {
            (self.action_bits & (1u32 << bit)) != 0
        }
    }

    /// Returns `true` if all bits in `mask` are set in `action_bits`.
    #[inline]
    pub const fn has_mask(self, mask: u32) -> bool {
        (self.action_bits & mask) == mask
    }

    /// Returns a copy with `bit` (`0..32`) set or cleared. Out-of-range bits are ignored.
    #[inline]
    pub const fn with_action(mut self, bit: u8, pressed: bool) -> Self {
        if bit < 32 {
            let mask = 1u32 << bit;
            if pressed {
                self.action_bits |= mask;
            } else {
                self.action_bits &= !mask;
            }
        }
        self
    }

    /// Losslessly widens a legacy v1 [`InputFrame`] into an [`InputFrameV2`].
    #[inline]
    pub const fn from_v1(frame: InputFrame) -> Self {
        let f = frame.clamped();
        Self {
            player_id: f.player_id,
            move_x: f.move_x,
            move_y: f.move_y,
            aim_x: f.aim_x,
            aim_y: f.aim_y,
            action_bits: f.buttons as u32,
        }
    }

    /// Losslessly narrows this v2 frame into a legacy v1 [`InputFrame`].
    ///
    /// Returns [`SimError::InvalidReplay`] if any high action bit (`16..32`) is set.
    pub fn try_to_v1(self) -> Result<InputFrame, SimError> {
        let high_bits = self.action_bits & 0xFFFF_0000;
        if high_bits != 0 {
            return Err(SimError::InvalidReplay(format!(
                "InputFrameV2 action_bits 0x{:08x} cannot be narrowed losslessly to v1 u16 buttons",
                self.action_bits
            )));
        }
        let f = self.clamped();
        Ok(InputFrame::new(
            f.player_id,
            f.move_x,
            f.move_y,
            f.aim_x,
            f.aim_y,
            f.action_bits as u16,
        ))
    }
}

impl From<InputFrame> for InputFrameV2 {
    #[inline]
    fn from(frame: InputFrame) -> Self {
        Self::from_v1(frame)
    }
}

impl TryFrom<InputFrameV2> for InputFrame {
    type Error = SimError;

    #[inline]
    fn try_from(frame: InputFrameV2) -> Result<Self, Self::Error> {
        frame.try_to_v1()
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

    /// Deserializes a replay log from JSON text supporting `format_version: 1` and `2`.
    ///
    /// Legacy v1 replays load directly; v2 replays are losslessly downcast when every
    /// entry's `action_bits` fits within `u16::MAX` (otherwise returns `SimError::InvalidReplay`).
    pub fn from_json(text: &str) -> Result<Self, SimError> {
        let (version, value) = parse_replay_value_and_version(text)?;
        match version {
            REPLAY_FORMAT_VERSION => serde_json::from_value::<Self>(value)
                .map_err(|err| SimError::InvalidReplay(err.to_string())),
            REPLAY_FORMAT_VERSION_V2 => {
                let v2: ReplayLogV2 = serde_json::from_value(value)
                    .map_err(|err| SimError::InvalidReplay(err.to_string()))?;
                v2.try_to_v1()
            }
            other => Err(SimError::InvalidReplay(format!(
                "unsupported replay format_version {other} (expected {REPLAY_FORMAT_VERSION} or {REPLAY_FORMAT_VERSION_V2})"
            ))),
        }
    }
}

/// Flat sparse v2 input row carrying a 32-bit `action_bits` mask.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayInputEntryV2 {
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
    /// Generalized action bitmask mapped from `input.toml` (bits `0..32`).
    pub action_bits: u32,
}

impl ReplayInputEntryV2 {
    /// Converts a `(tick, InputFrameV2)` pair into a v2 replay entry.
    #[inline]
    pub const fn from_frame(tick: Tick, frame: InputFrameV2) -> Self {
        let f = frame.clamped();
        Self {
            tick: tick.as_u64(),
            player_id: f.player_id,
            move_x: f.move_x,
            move_y: f.move_y,
            aim_x: f.aim_x,
            aim_y: f.aim_y,
            action_bits: f.action_bits,
        }
    }

    /// Converts this entry into a clamped [`InputFrameV2`].
    #[inline]
    pub const fn to_frame(self) -> InputFrameV2 {
        InputFrameV2::new(
            self.player_id,
            self.move_x,
            self.move_y,
            self.aim_x,
            self.aim_y,
            self.action_bits,
        )
    }

    /// Losslessly widens a legacy v1 [`ReplayInputEntry`] into a [`ReplayInputEntryV2`].
    #[inline]
    pub const fn from_v1(entry: ReplayInputEntry) -> Self {
        let f = entry.to_frame();
        Self::from_frame(Tick::new(entry.tick), InputFrameV2::from_v1(f))
    }

    /// Losslessly narrows this v2 entry into a legacy v1 [`ReplayInputEntry`].
    pub fn try_to_v1(self) -> Result<ReplayInputEntry, SimError> {
        let frame = self.to_frame().try_to_v1()?;
        Ok(ReplayInputEntry::from_frame(Tick::new(self.tick), frame))
    }
}

impl From<ReplayInputEntry> for ReplayInputEntryV2 {
    #[inline]
    fn from(entry: ReplayInputEntry) -> Self {
        Self::from_v1(entry)
    }
}

impl TryFrom<ReplayInputEntryV2> for ReplayInputEntry {
    type Error = SimError;

    #[inline]
    fn try_from(entry: ReplayInputEntryV2) -> Result<Self, Self::Error> {
        entry.try_to_v1()
    }
}

/// Horizon 4 `.replay.json` log carrying 32-bit `action_bits` inputs (`format_version: 2`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayLogV2 {
    /// Replay schema format version (always `2`).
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
    /// Sparse v2 input rows sorted by `(tick, player_id)`.
    pub inputs: Vec<ReplayInputEntryV2>,
    /// Expected checkpoint hashes verified during replay.
    pub expected_checkpoints: Vec<ReplayCheckpoint>,
    /// Rule IDs of expected invariant violations (empty for clean regression runs).
    #[serde(default)]
    pub expected_violations: Vec<String>,
}

impl Default for ReplayLogV2 {
    fn default() -> Self {
        Self {
            format_version: REPLAY_FORMAT_VERSION_V2,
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

impl ReplayLogV2 {
    /// Losslessly upcasts a legacy v1 [`ReplayLog`] to [`ReplayLogV2`].
    #[must_use]
    pub fn from_v1(v1: &ReplayLog) -> Self {
        Self {
            format_version: REPLAY_FORMAT_VERSION_V2,
            engine_version: v1.engine_version.clone(),
            blueprint: v1.blueprint.clone(),
            spec_hash: v1.spec_hash.clone(),
            script_hashes: v1.script_hashes.clone(),
            level_id: v1.level_id.clone(),
            seed: v1.seed,
            tick_hz: v1.tick_hz,
            total_ticks: v1.total_ticks,
            hold_mode: v1.hold_mode,
            inputs: v1
                .inputs
                .iter()
                .copied()
                .map(ReplayInputEntryV2::from_v1)
                .collect(),
            expected_checkpoints: v1.expected_checkpoints.clone(),
            expected_violations: v1.expected_violations.clone(),
        }
    }

    /// Losslessly downcasts this v2 log to a legacy v1 [`ReplayLog`].
    ///
    /// Returns [`SimError::InvalidReplay`] if any input uses action bits `16..32`.
    pub fn try_to_v1(&self) -> Result<ReplayLog, SimError> {
        let mut inputs = Vec::with_capacity(self.inputs.len());
        for &entry in &self.inputs {
            inputs.push(entry.try_to_v1()?);
        }
        Ok(ReplayLog {
            format_version: REPLAY_FORMAT_VERSION,
            engine_version: self.engine_version.clone(),
            blueprint: self.blueprint.clone(),
            spec_hash: self.spec_hash.clone(),
            script_hashes: self.script_hashes.clone(),
            level_id: self.level_id.clone(),
            seed: self.seed,
            tick_hz: self.tick_hz,
            total_ticks: self.total_ticks,
            hold_mode: self.hold_mode,
            inputs,
            expected_checkpoints: self.expected_checkpoints.clone(),
            expected_violations: self.expected_violations.clone(),
        })
    }

    /// Groups sparse v2 frames by tick, clamped and sorted by `player_id`.
    #[must_use]
    pub fn to_input_frames_v2(&self) -> BTreeMap<Tick, Vec<InputFrameV2>> {
        let mut map: BTreeMap<Tick, Vec<InputFrameV2>> = BTreeMap::new();
        for &entry in &self.inputs {
            let tick = Tick::new(entry.tick);
            let frame = entry.to_frame();
            let list = map.entry(tick).or_default();
            if let Some(existing) = list.iter_mut().find(|f| f.player_id == frame.player_id) {
                *existing = frame;
            } else {
                list.push(frame);
                list.sort_by_key(|f| f.player_id);
            }
        }
        map
    }

    /// Converts sparse v2 entries into a legacy v1 [`InputScript`] when all bits fit in `u16`.
    pub fn to_input_script_v1(&self) -> Result<InputScript, SimError> {
        let mut script = InputScript::with_hold_mode(self.hold_mode);
        for &entry in &self.inputs {
            let frame = entry.to_frame().try_to_v1()?;
            script.set_frame(Tick::new(entry.tick), frame);
        }
        Ok(script)
    }

    /// Serializes this v2 replay log to canonical key-sorted pretty JSON.
    pub fn to_canonical_json(&self) -> Result<String, SimError> {
        let value =
            serde_json::to_value(self).map_err(|err| SimError::InvalidReplay(err.to_string()))?;
        let canonical = canonicalize_json(&value);
        serde_json::to_string_pretty(&canonical)
            .map_err(|err| SimError::InvalidReplay(err.to_string()))
    }

    /// Deserializes a replay log from JSON text accepting both `format_version: 1` (losslessly
    /// upcast to v2) and `format_version: 2`.
    pub fn from_json(text: &str) -> Result<Self, SimError> {
        let (version, value) = parse_replay_value_and_version(text)?;
        match version {
            REPLAY_FORMAT_VERSION => {
                let v1: ReplayLog = serde_json::from_value(value)
                    .map_err(|err| SimError::InvalidReplay(err.to_string()))?;
                Ok(Self::from_v1(&v1))
            }
            REPLAY_FORMAT_VERSION_V2 => serde_json::from_value::<Self>(value)
                .map_err(|err| SimError::InvalidReplay(err.to_string())),
            other => Err(SimError::InvalidReplay(format!(
                "unsupported replay format_version {other} (expected {REPLAY_FORMAT_VERSION} or {REPLAY_FORMAT_VERSION_V2})"
            ))),
        }
    }
}

fn parse_replay_value_and_version(text: &str) -> Result<(u16, serde_json::Value), SimError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|err| SimError::InvalidReplay(err.to_string()))?;
    let raw_version = value
        .get("format_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            SimError::InvalidReplay("missing or non-integer `format_version` field".to_string())
        })?;
    let version = u16::try_from(raw_version).map_err(|_| {
        SimError::InvalidReplay(format!(
            "unsupported replay format_version {raw_version} (expected {REPLAY_FORMAT_VERSION} or {REPLAY_FORMAT_VERSION_V2})"
        ))
    })?;
    Ok((version, value))
}
