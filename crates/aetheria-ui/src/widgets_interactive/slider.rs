//! Stateful stepped slider with deterministic snapping, drag state, and thumb geometry.

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::layout::IntRect;

/// Slider travel orientation.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SliderOrientation {
    /// Minimum at the left, maximum at the right.
    #[default]
    Horizontal,
    /// Minimum at the bottom, maximum at the top.
    Vertical,
}

/// Serializable slider action consumed by [`Slider::apply`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UiSliderAction {
    /// Set the value directly (clamped and snapped to `step`).
    SetValue {
        /// Requested numeric value.
        value: f32,
    },
    /// Increment/decrement by `steps` discrete steps.
    StepBy {
        /// Signed number of steps.
        steps: i32,
    },
    /// Set a normalized `0.0..=1.0` ratio mapped between `min` and `max`.
    SetRatio {
        /// Normalized ratio.
        ratio: f32,
    },
    /// Set a `0.0..=100.0` percentage mapped between `min` and `max`.
    SetPercent {
        /// Percentage of the slider range.
        percent: f32,
    },
    /// Increment by one step.
    Increment,
    /// Decrement by one step.
    Decrement,
    /// Begin a pointer drag without changing the value.
    BeginDrag,
    /// Drag the pointer to a normalized `0.0..=1.0` ratio (begins drag if needed).
    DragTo {
        /// Normalized pointer ratio along the track.
        ratio: f32,
    },
    /// End a pointer drag.
    EndDrag,
    /// Snap to minimum.
    Home,
    /// Snap to maximum.
    End,
    /// Give keyboard focus to the slider.
    Focus,
    /// Remove keyboard focus from the slider.
    Blur,
}

/// Events emitted when a [`Slider`] processes an interaction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SliderEvent {
    /// Value changed after snapping/clamping.
    ValueChanged {
        /// Resulting value.
        value: f32,
        /// Resulting normalized ratio (`0.0..=1.0`).
        ratio: f32,
        /// `true` when the requested value was clamped into `[min, max]`.
        clamped: bool,
    },
    /// Pointer drag started.
    DragStarted,
    /// Pointer drag ended.
    DragEnded,
    /// Slider gained keyboard focus.
    Focused,
    /// Slider lost keyboard focus.
    Blurred,
}

/// Stateful slider with `min..=max` range, discrete `step` snapping, and drag state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Slider {
    /// Minimum value.
    pub min: f32,
    /// Maximum value (`>= min`).
    pub max: f32,
    /// Current snapped value in `min..=max`.
    pub value: f32,
    /// Snap increment (`0.0` means continuous; keyboard steps use 1% of range).
    pub step: f32,
    /// Travel orientation.
    pub orientation: SliderOrientation,
    /// Whether a pointer drag is currently in progress.
    pub dragging: bool,
    /// Whether the slider currently holds keyboard focus.
    pub focused: bool,
}

impl Default for Slider {
    fn default() -> Self {
        Self::new(0.0, 100.0, 0.0, 1.0)
    }
}

impl Slider {
    /// Creates a slider normalized to a valid range/step with `value` clamped and snapped.
    #[must_use]
    pub fn new(min: f32, max: f32, value: f32, step: f32) -> Self {
        let min = if min.is_finite() { quantize(min) } else { 0.0 };
        let max = if max.is_finite() {
            quantize(max.max(min))
        } else {
            min
        };
        let step = if step.is_finite() && step > 0.0 {
            quantize(step)
        } else {
            0.0
        };
        let mut slider = Self {
            min,
            max,
            value: min,
            step,
            orientation: SliderOrientation::Horizontal,
            dragging: false,
            focused: false,
        };
        let _ = slider.set_value(value);
        slider
    }

    /// Restores a slider from a serialized state, normalizing bounds and clamping value.
    #[must_use]
    pub fn with_state(
        min: f32,
        max: f32,
        value: f32,
        step: f32,
        orientation: SliderOrientation,
        dragging: bool,
        focused: bool,
    ) -> Self {
        let mut slider = Self::new(min, max, value, step);
        slider.orientation = orientation;
        slider.dragging = dragging;
        slider.focused = focused;
        slider
    }

    /// Normalized value ratio (`0.0..=1.0`); returns `0.0` for a degenerate range.
    #[must_use]
    pub fn ratio(&self) -> f32 {
        let span = self.max - self.min;
        if span <= 0.0 {
            0.0
        } else {
            canonicalize_f32(((self.value - self.min) / span).clamp(0.0, 1.0))
        }
    }

    /// Normalized value percentage (`0.0..=100.0`).
    #[must_use]
    pub fn percent(&self) -> f32 {
        canonicalize_f32(self.ratio() * 100.0)
    }

    fn snap(&self, raw: f32) -> f32 {
        let clamped = raw.clamp(self.min, self.max);
        let snapped = if self.step > 0.0 && self.max > self.min {
            let steps = ((clamped - self.min) / self.step).round();
            (self.min + steps * self.step).clamp(self.min, self.max)
        } else {
            clamped
        };
        quantize(snapped)
    }

    /// Sets the value, clamping into range and snapping to `step`.
    pub fn set_value(&mut self, value: f32) -> Vec<SliderEvent> {
        if !value.is_finite() {
            return Vec::new();
        }
        let clamped = value < self.min || value > self.max;
        let next = self.snap(value);
        if next == self.value {
            return Vec::new();
        }
        self.value = next;
        vec![SliderEvent::ValueChanged {
            value: self.value,
            ratio: self.ratio(),
            clamped,
        }]
    }

    /// Sets the normalized ratio in `0.0..=1.0`, mapped and snapped to the value range.
    pub fn set_ratio(&mut self, ratio: f32) -> Vec<SliderEvent> {
        if !ratio.is_finite() {
            return Vec::new();
        }
        let mapped = self.min + ratio.clamp(0.0, 1.0) * (self.max - self.min);
        self.set_value(mapped)
    }

    /// Sets a percentage in `0.0..=100.0`, mapped and snapped to the value range.
    pub fn set_percent(&mut self, percent: f32) -> Vec<SliderEvent> {
        if !percent.is_finite() {
            return Vec::new();
        }
        self.set_ratio(percent / 100.0)
    }

    /// Increments/decrements by `steps` discrete increments. When `step == 0.0`,
    /// each step moves by 1% of the slider range.
    pub fn step_by(&mut self, steps: i32) -> Vec<SliderEvent> {
        let delta = if self.step > 0.0 {
            self.step * steps as f32
        } else {
            (self.max - self.min) * 0.01 * steps as f32
        };
        self.set_value(self.value + delta)
    }

    /// Increments the value by one step.
    pub fn increment(&mut self) -> Vec<SliderEvent> {
        self.step_by(1)
    }

    /// Decrements the value by one step.
    pub fn decrement(&mut self) -> Vec<SliderEvent> {
        self.step_by(-1)
    }

    /// Snaps to the minimum value.
    pub fn home(&mut self) -> Vec<SliderEvent> {
        self.set_value(self.min)
    }

    /// Snaps to the maximum value.
    pub fn end(&mut self) -> Vec<SliderEvent> {
        self.set_value(self.max)
    }

    /// Marks the slider as being dragged, emitting `DragStarted` on transition.
    pub fn begin_drag(&mut self) -> Vec<SliderEvent> {
        if self.dragging {
            return Vec::new();
        }
        self.dragging = true;
        vec![SliderEvent::DragStarted]
    }

    /// Drags the slider pointer to a normalized `0.0..=1.0` ratio.
    pub fn drag_to(&mut self, ratio: f32) -> Vec<SliderEvent> {
        if !ratio.is_finite() {
            return Vec::new();
        }
        let mut events = self.begin_drag();
        events.extend(self.set_ratio(ratio));
        events
    }

    /// Ends an in-progress drag, emitting `DragEnded` on transition.
    pub fn end_drag(&mut self) -> Vec<SliderEvent> {
        if !self.dragging {
            return Vec::new();
        }
        self.dragging = false;
        vec![SliderEvent::DragEnded]
    }

    /// Focuses or blurs the slider, emitting the corresponding event on transition.
    pub fn set_focused(&mut self, focused: bool) -> Vec<SliderEvent> {
        if self.focused == focused {
            return Vec::new();
        }
        self.focused = focused;
        vec![if focused {
            SliderEvent::Focused
        } else {
            SliderEvent::Blurred
        }]
    }

    /// Dispatches a serializable [`UiSliderAction`].
    pub fn apply(&mut self, action: &UiSliderAction) -> Vec<SliderEvent> {
        match action {
            UiSliderAction::SetValue { value } => self.set_value(*value),
            UiSliderAction::StepBy { steps } => self.step_by(*steps),
            UiSliderAction::SetRatio { ratio } => self.set_ratio(*ratio),
            UiSliderAction::SetPercent { percent } => self.set_percent(*percent),
            UiSliderAction::Increment => self.increment(),
            UiSliderAction::Decrement => self.decrement(),
            UiSliderAction::BeginDrag => self.begin_drag(),
            UiSliderAction::DragTo { ratio } => self.drag_to(*ratio),
            UiSliderAction::EndDrag => self.end_drag(),
            UiSliderAction::Home => self.home(),
            UiSliderAction::End => self.end(),
            UiSliderAction::Focus => self.set_focused(true),
            UiSliderAction::Blur => self.set_focused(false),
        }
    }

    /// Computes deterministic thumb rectangle inside `track` pixels with `thumb_px` thickness.
    #[must_use]
    pub fn thumb_rect(&self, track: IntRect, thumb_px: i32) -> IntRect {
        let ratio = self.ratio();
        match self.orientation {
            SliderOrientation::Horizontal => {
                let w = thumb_px.max(1).min(track.w.max(0));
                let travel = (track.w - w).max(0);
                let x = track.x + (travel as f32 * ratio).round() as i32;
                IntRect::new(x, track.y, w, track.h.max(0))
            }
            SliderOrientation::Vertical => {
                let h = thumb_px.max(1).min(track.h.max(0));
                let travel = (track.h - h).max(0);
                let y = track.y + ((1.0 - ratio) * travel as f32).round() as i32;
                IntRect::new(track.x, y, track.w.max(0), h)
            }
        }
    }
}

fn quantize(x: f32) -> f32 {
    canonicalize_f32((x * 10_000.0).round() / 10_000.0)
}
