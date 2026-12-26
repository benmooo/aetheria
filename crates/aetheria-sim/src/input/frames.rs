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

/// Controls how omitted ticks in a sparse [`super::InputScript`] are filled.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum HoldMode {
    /// Hold the most recent input frame at or before the current tick (default).
    #[default]
    HoldLast,
    /// Omitted ticks emit no input frames (neutral).
    Neutral,
}
