//! Stateful clipped scroll viewport with deterministic offset clamping and thumb geometry.

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::layout::IntRect;

/// Scroll axis selector for scrollbar thumb geometry and drag helpers.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScrollAxis {
    /// Horizontal axis.
    #[default]
    Horizontal,
    /// Vertical axis.
    Vertical,
}

/// Deterministic pixel geometry for a scrollbar thumb along one axis.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScrollbarThumb {
    /// Thumb offset in pixels from the start of the scrollbar track.
    pub offset_px: i32,
    /// Thumb length in pixels.
    pub length_px: i32,
}

/// Events emitted when a [`ScrollView`] processes an interaction.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScrollViewEvent {
    /// Scroll offset changed (or was clamped back into range).
    Scrolled {
        /// Resulting clamped horizontal offset.
        offset_x: i32,
        /// Resulting clamped vertical offset.
        offset_y: i32,
        /// `true` when the requested offset was outside the scrollable range.
        clamped: bool,
    },
    /// Content dimensions were updated.
    ContentResized {
        /// New non-negative content width in pixels.
        content_w: i32,
        /// New non-negative content height in pixels.
        content_h: i32,
    },
}

/// Stateful scroll viewport tracking viewport, content, and scroll offsets in pixels.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScrollView {
    /// Viewport width in pixels.
    pub viewport_w: i32,
    /// Viewport height in pixels.
    pub viewport_h: i32,
    /// Scrollable content width in pixels.
    pub content_w: i32,
    /// Scrollable content height in pixels.
    pub content_h: i32,
    /// Current horizontal scroll offset in pixels (`0..=max_offset_x`).
    pub offset_x: i32,
    /// Current vertical scroll offset in pixels (`0..=max_offset_y`).
    pub offset_y: i32,
}

impl Default for ScrollView {
    fn default() -> Self {
        Self::new(0, 0, 0, 0)
    }
}

impl ScrollView {
    /// Creates a scroll view, clamping sizes to non-negative pixels and offset to zero.
    #[must_use]
    pub fn new(viewport_w: i32, viewport_h: i32, content_w: i32, content_h: i32) -> Self {
        let mut view = Self {
            viewport_w: viewport_w.max(0),
            viewport_h: viewport_h.max(0),
            content_w: content_w.max(0),
            content_h: content_h.max(0),
            offset_x: 0,
            offset_y: 0,
        };
        let _ = view.set_offset(0, 0);
        view
    }

    /// Restores a scroll view from persisted state, normalizing sizes and clamping offsets.
    #[must_use]
    pub fn with_offset(
        viewport_w: i32,
        viewport_h: i32,
        content_w: i32,
        content_h: i32,
        offset_x: i32,
        offset_y: i32,
    ) -> Self {
        let mut view = Self::new(viewport_w, viewport_h, content_w, content_h);
        let _ = view.set_offset(offset_x, offset_y);
        view
    }

    /// Maximum horizontal scroll offset (`max(0, content_w - viewport_w)`).
    #[inline]
    pub fn max_offset_x(&self) -> i32 {
        self.content_w.saturating_sub(self.viewport_w).max(0)
    }

    /// Maximum vertical scroll offset (`max(0, content_h - viewport_h)`).
    #[inline]
    pub fn max_offset_y(&self) -> i32 {
        self.content_h.saturating_sub(self.viewport_h).max(0)
    }

    /// Returns `(max_offset_x, max_offset_y)`.
    #[inline]
    pub fn max_offset(&self) -> (i32, i32) {
        (self.max_offset_x(), self.max_offset_y())
    }

    /// Returns `true` when content exceeds the viewport horizontally.
    #[inline]
    pub fn can_scroll_x(&self) -> bool {
        self.max_offset_x() > 0
    }

    /// Returns `true` when content exceeds the viewport vertically.
    #[inline]
    pub fn can_scroll_y(&self) -> bool {
        self.max_offset_y() > 0
    }

    /// Sets the scroll offset, clamping each axis deterministically into range.
    pub fn set_offset(&mut self, x: i32, y: i32) -> Vec<ScrollViewEvent> {
        let cx = x.clamp(0, self.max_offset_x());
        let cy = y.clamp(0, self.max_offset_y());
        let clamped = cx != x || cy != y;
        let changed = cx != self.offset_x || cy != self.offset_y;
        self.offset_x = cx;
        self.offset_y = cy;
        if changed || clamped {
            vec![ScrollViewEvent::Scrolled {
                offset_x: cx,
                offset_y: cy,
                clamped,
            }]
        } else {
            Vec::new()
        }
    }

    /// Scrolls relative to the current offset with saturating integer addition.
    pub fn scroll_by(&mut self, dx: i32, dy: i32) -> Vec<ScrollViewEvent> {
        self.set_offset(
            self.offset_x.saturating_add(dx),
            self.offset_y.saturating_add(dy),
        )
    }

    /// Consumes a mouse-wheel/trackpad scroll delta in pixels.
    pub fn handle_wheel(&mut self, dx: i32, dy: i32) -> Vec<ScrollViewEvent> {
        self.scroll_by(dx, dy)
    }

    /// Adjusts content dimensions, clamps the offset, and reports resize + scroll events.
    pub fn set_content_size(&mut self, content_w: i32, content_h: i32) -> Vec<ScrollViewEvent> {
        let w = content_w.max(0);
        let h = content_h.max(0);
        let mut events = Vec::new();
        if w != self.content_w || h != self.content_h {
            self.content_w = w;
            self.content_h = h;
            events.push(ScrollViewEvent::ContentResized {
                content_w: w,
                content_h: h,
            });
        }
        events.extend(self.set_offset(self.offset_x, self.offset_y));
        events
    }

    /// Scrolls the minimal distance required to bring `item_rect` (in content coordinates)
    /// fully into view. Items larger than the viewport align to their leading edge.
    pub fn scroll_to_visible(&mut self, item_rect: IntRect) -> Vec<ScrollViewEvent> {
        let mut target_x = self.offset_x;
        if item_rect.w >= self.viewport_w || item_rect.x < self.offset_x {
            target_x = item_rect.x;
        } else if item_rect.right() > self.offset_x.saturating_add(self.viewport_w) {
            target_x = item_rect.right().saturating_sub(self.viewport_w);
        }

        let mut target_y = self.offset_y;
        if item_rect.h >= self.viewport_h || item_rect.y < self.offset_y {
            target_y = item_rect.y;
        } else if item_rect.bottom() > self.offset_y.saturating_add(self.viewport_h) {
            target_y = item_rect.bottom().saturating_sub(self.viewport_h);
        }

        self.set_offset(target_x, target_y)
    }

    /// Rectangle of content currently visible in content coordinates.
    #[must_use]
    pub fn visible_rect(&self) -> IntRect {
        let x = self.offset_x.min(self.content_w);
        let y = self.offset_y.min(self.content_h);
        let w = self
            .viewport_w
            .min(self.content_w.saturating_sub(self.offset_x))
            .max(0);
        let h = self
            .viewport_h
            .min(self.content_h.saturating_sub(self.offset_y))
            .max(0);
        IntRect::new(x, y, w, h)
    }

    /// Fraction of content visible on each axis (`1.0` when content fits or is empty).
    #[must_use]
    pub fn content_ratio(&self) -> (f32, f32) {
        let rx = if self.content_w <= 0 || self.content_w <= self.viewport_w {
            1.0
        } else {
            canonicalize_f32(self.viewport_w as f32 / self.content_w as f32)
        };
        let ry = if self.content_h <= 0 || self.content_h <= self.viewport_h {
            1.0
        } else {
            canonicalize_f32(self.viewport_h as f32 / self.content_h as f32)
        };
        (rx, ry)
    }

    /// Computes scrollbar thumb geometry along `axis` for a track of `track_px` pixels.
    /// Returns `None` when scrolling is not needed or the track has non-positive length.
    #[must_use]
    pub fn scrollbar_thumb(&self, axis: ScrollAxis, track_px: i32) -> Option<ScrollbarThumb> {
        if track_px <= 0 {
            return None;
        }
        let (viewport, content, offset, max_offset) = match axis {
            ScrollAxis::Horizontal => (
                self.viewport_w,
                self.content_w,
                self.offset_x,
                self.max_offset_x(),
            ),
            ScrollAxis::Vertical => (
                self.viewport_h,
                self.content_h,
                self.offset_y,
                self.max_offset_y(),
            ),
        };
        if content <= viewport || max_offset <= 0 {
            return None;
        }
        let track = i64::from(track_px);
        let length = (track * i64::from(viewport) / i64::from(content)).max(1);
        let length = length.min(track);
        let travel = track - length;
        let offset_px = if travel <= 0 {
            0
        } else {
            (travel * i64::from(offset) / i64::from(max_offset)) as i32
        };
        Some(ScrollbarThumb {
            offset_px,
            length_px: length as i32,
        })
    }

    /// Drags a scrollbar thumb by `delta_px` pixels along `axis`, converting thumb travel
    /// linearly to content offset. Returns emitted scroll events.
    pub fn drag_thumb(
        &mut self,
        axis: ScrollAxis,
        track_px: i32,
        delta_px: i32,
    ) -> Vec<ScrollViewEvent> {
        let Some(thumb) = self.scrollbar_thumb(axis, track_px) else {
            return Vec::new();
        };
        let travel = track_px.saturating_sub(thumb.length_px);
        if travel <= 0 || delta_px == 0 {
            return Vec::new();
        }
        let content_delta =
            (i64::from(delta_px) * i64::from(self.max_offset_for(axis)) / i64::from(travel)) as i32;
        match axis {
            ScrollAxis::Horizontal => self.scroll_by(content_delta, 0),
            ScrollAxis::Vertical => self.scroll_by(0, content_delta),
        }
    }

    fn max_offset_for(&self, axis: ScrollAxis) -> i32 {
        match axis {
            ScrollAxis::Horizontal => self.max_offset_x(),
            ScrollAxis::Vertical => self.max_offset_y(),
        }
    }
}
