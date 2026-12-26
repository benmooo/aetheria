//! Native cross-platform gamepad poller backed by `gilrs` (`gamepad` feature).

use gilrs::{Axis, Button, EventType, Gilrs};

use crate::input::{GamepadAxis, GamepadButton, RawInputEvent};

/// Default deadzone applied to analog stick samples in [`GilrsGamepadPoller`].
pub const DEFAULT_GAMEPAD_DEADZONE: f32 = 0.15;

/// Optional `gilrs` gamepad event poller returning platform-agnostic [`RawInputEvent`]s.
pub struct GilrsGamepadPoller {
    gilrs: Option<Gilrs>,
    deadzone: f32,
}

impl GilrsGamepadPoller {
    /// Initializes `gilrs` when available, gracefully returning a disabled noop poller if
    /// the host OS does not expose a gamepad service.
    #[must_use]
    pub fn try_new() -> Self {
        let gilrs = Gilrs::new().ok();
        Self {
            gilrs,
            deadzone: DEFAULT_GAMEPAD_DEADZONE,
        }
    }

    /// Returns `true` when `gilrs` initialized successfully.
    #[must_use]
    pub const fn is_available(&self) -> bool {
        self.gilrs.is_some()
    }

    /// Overrides the analog stick deadzone (`0.0..0.95`).
    #[must_use]
    pub fn with_deadzone(mut self, deadzone: f32) -> Self {
        self.deadzone = if deadzone.is_finite() {
            deadzone.clamp(0.0, 0.95)
        } else {
            DEFAULT_GAMEPAD_DEADZONE
        };
        self
    }

    /// Drains pending gamepad button and axis events into [`RawInputEvent`] values.
    pub fn poll_events(&mut self) -> Vec<RawInputEvent> {
        let Some(gilrs) = &mut self.gilrs else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Some(ev) = gilrs.next_event() {
            match ev.event {
                EventType::ButtonPressed(btn, _) => {
                    if let Some(mapped) = map_gilrs_button(btn) {
                        out.push(RawInputEvent::GamepadButton {
                            button: mapped,
                            pressed: true,
                        });
                    }
                }
                EventType::ButtonReleased(btn, _) => {
                    if let Some(mapped) = map_gilrs_button(btn) {
                        out.push(RawInputEvent::GamepadButton {
                            button: mapped,
                            pressed: false,
                        });
                    }
                }
                EventType::AxisChanged(axis, val, _) => {
                    if let Some((mapped, normalized)) = map_gilrs_axis(axis, val, self.deadzone) {
                        out.push(RawInputEvent::GamepadAxis {
                            axis: mapped,
                            value: normalized,
                        });
                    }
                }
                EventType::Disconnected => {
                    out.push(RawInputEvent::ClearAll);
                }
                _ => {}
            }
        }
        out
    }
}

/// Maps a `gilrs::Button` into Aetheria's canonical [`GamepadButton`].
#[must_use]
pub const fn map_gilrs_button(button: Button) -> Option<GamepadButton> {
    match button {
        Button::South => Some(GamepadButton::South),
        Button::East => Some(GamepadButton::East),
        Button::West => Some(GamepadButton::West),
        Button::North => Some(GamepadButton::North),
        Button::LeftTrigger => Some(GamepadButton::LeftShoulder),
        Button::RightTrigger => Some(GamepadButton::RightShoulder),
        Button::LeftTrigger2 => Some(GamepadButton::LeftTrigger),
        Button::RightTrigger2 => Some(GamepadButton::RightTrigger),
        Button::Start => Some(GamepadButton::Start),
        Button::Select => Some(GamepadButton::Select),
        Button::DPadUp => Some(GamepadButton::DPadUp),
        Button::DPadDown => Some(GamepadButton::DPadDown),
        Button::DPadLeft => Some(GamepadButton::DPadLeft),
        Button::DPadRight => Some(GamepadButton::DPadRight),
        Button::LeftThumb => Some(GamepadButton::LeftThumb),
        Button::RightThumb => Some(GamepadButton::RightThumb),
        _ => None,
    }
}

/// Maps a `gilrs::Axis` sample into Aetheria's Y-down [`GamepadAxis`] with deadzone filtering.
#[must_use]
pub fn map_gilrs_axis(axis: Axis, value: f32, deadzone: f32) -> Option<(GamepadAxis, f32)> {
    let raw = if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let dz = deadzone.clamp(0.0, 0.95);
    let filtered = if raw.abs() < dz { 0.0 } else { raw };

    match axis {
        Axis::LeftStickX => Some((GamepadAxis::LeftStickX, filtered)),
        // gilrs reports +Y as up; Aetheria uses Y-down world coordinates.
        Axis::LeftStickY => Some((GamepadAxis::LeftStickY, -filtered)),
        Axis::RightStickX => Some((GamepadAxis::RightStickX, filtered)),
        Axis::RightStickY => Some((GamepadAxis::RightStickY, -filtered)),
        Axis::LeftZ => Some((GamepadAxis::LeftTrigger, filtered.max(0.0))),
        Axis::RightZ => Some((GamepadAxis::RightTrigger, filtered.max(0.0))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_standard_buttons_and_axes_with_deadzone_and_y_flip() {
        assert_eq!(map_gilrs_button(Button::South), Some(GamepadButton::South));
        assert_eq!(
            map_gilrs_button(Button::LeftTrigger),
            Some(GamepadButton::LeftShoulder)
        );
        assert_eq!(
            map_gilrs_button(Button::RightTrigger2),
            Some(GamepadButton::RightTrigger)
        );
        assert_eq!(map_gilrs_button(Button::Start), Some(GamepadButton::Start));
        assert_eq!(map_gilrs_button(Button::Unknown), None);

        assert_eq!(
            map_gilrs_axis(Axis::LeftStickX, 0.08, 0.15),
            Some((GamepadAxis::LeftStickX, 0.0))
        );
        assert_eq!(
            map_gilrs_axis(Axis::LeftStickX, 0.75, 0.15),
            Some((GamepadAxis::LeftStickX, 0.75))
        );
        // Up on stick (+1.0 in gilrs) maps to negative Y (north) in Aetheria Y-down space.
        assert_eq!(
            map_gilrs_axis(Axis::LeftStickY, 1.0, 0.15),
            Some((GamepadAxis::LeftStickY, -1.0))
        );
        assert_eq!(
            map_gilrs_axis(Axis::RightZ, -0.5, 0.15),
            Some((GamepadAxis::RightTrigger, 0.0))
        );
        assert_eq!(
            map_gilrs_axis(Axis::RightZ, 0.8, 0.15),
            Some((GamepadAxis::RightTrigger, 0.8))
        );
    }
}
