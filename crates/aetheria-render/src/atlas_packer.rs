//! Deterministic power-of-two sprite atlas packing with padding/extrusion and BLAKE3 layout hashes.
//!
//! The packer sorts items canonically (footprint height descending, width descending, id ascending)
//! so input order never affects the result. Each item receives a padded footprint of
//! `width + 2 * (padding + extrusion)` by `height + 2 * (padding + extrusion)`; the exported
//! [`AtlasRect`] is the content rectangle inside that footprint (`x + border, y + border`).
//! Inflating an exported rect by `padding + extrusion` on every side yields its non-overlapping
//! footprint, which is guaranteed to lie within the page.

use std::collections::{BTreeMap, BTreeSet};

use blake3::Hasher;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default transparent padding in pixels reserved around each item.
pub const DEFAULT_ATLAS_PADDING: u32 = 2;
/// Default extrusion border in pixels reserved around each item.
pub const DEFAULT_ATLAS_EXTRUSION: u32 = 1;
/// Default maximum page dimension (must be a power of two).
pub const DEFAULT_ATLAS_MAX_PAGE_SIZE: u32 = 1024;

/// Hash domain tag separating atlas layout hashes from other BLAKE3 uses.
pub const ATLAS_LAYOUT_HASH_DOMAIN: &[u8] = b"aetheria.sprite_atlas.page.v1";

/// Integer pixel rectangle (`x`, `y`, `width`, `height`).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct AtlasRect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Rectangle width in pixels.
    pub width: u32,
    /// Rectangle height in pixels.
    pub height: u32,
}

impl AtlasRect {
    /// Creates a rectangle.
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Exclusive right edge (`x + width`, saturating).
    #[must_use]
    pub const fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// Exclusive bottom edge (`y + height`, saturating).
    #[must_use]
    pub const fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// Area in pixels (`width * height` as `u64`).
    #[must_use]
    pub const fn area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    /// Returns `true` when width or height is zero.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Returns `true` when the two rectangles share positive-area overlap.
    ///
    /// Touching edges do not count as overlap.
    #[must_use]
    pub const fn overlaps(&self, other: &Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// Returns `true` when `inner` lies fully inside this rectangle (inclusive edges).
    #[must_use]
    pub const fn contains_rect(&self, inner: &Self) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.right() <= self.right()
            && inner.bottom() <= self.bottom()
    }

    /// Expands the rectangle by `amount` on every side, returning `None` on overflow/underflow.
    #[must_use]
    pub fn inflate(&self, amount: u32) -> Option<Self> {
        let dilation = amount.checked_mul(2)?;
        Some(Self {
            x: self.x.checked_sub(amount)?,
            y: self.y.checked_sub(amount)?,
            width: self.width.checked_add(dilation)?,
            height: self.height.checked_add(dilation)?,
        })
    }
}

/// Input sprite item for [`SpriteAtlasPacker::pack`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AtlasItem {
    /// Unique item identifier (`BTreeMap` key in the resulting page).
    pub id: String,
    /// Content width in pixels (`> 0`).
    pub width: u32,
    /// Content height in pixels (`> 0`).
    pub height: u32,
}

impl AtlasItem {
    /// Creates a sprite item.
    #[must_use]
    pub fn new(id: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            id: id.into(),
            width,
            height,
        }
    }
}

/// One packed atlas page with canonical id-sorted content rectangles.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AtlasPage {
    /// Page width in pixels (a power of two `<= max_page_size`).
    pub width: u32,
    /// Page height in pixels (a power of two `<= max_page_size`).
    pub height: u32,
    /// Content rectangles keyed and sorted by item id.
    pub rects: BTreeMap<String, AtlasRect>,
    /// Sum of content rectangle areas in pixels (`sum(rect.area())`).
    pub used_area: u64,
    /// Lowercase 64-character `BLAKE3` hex hash of packer config + page dimensions + placements.
    pub layout_hash: String,
}

impl AtlasPage {
    /// Returns the content rectangle for `id`, if packed on this page.
    #[must_use]
    pub fn rect(&self, id: &str) -> Option<&AtlasRect> {
        self.rects.get(id)
    }
}

/// Validation and packing failure for [`SpriteAtlasPacker`].
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum AtlasPackError {
    /// Packer configuration is invalid.
    #[error("invalid atlas packer configuration: {0}")]
    InvalidConfig(&'static str),
    /// Item has zero width or height.
    #[error("atlas item `{0}` has zero width or height")]
    ZeroDimension(String),
    /// Two items share the same id.
    #[error("duplicate atlas item id `{0}`")]
    DuplicateId(String),
    /// Item content plus padding/extrusion exceeds `max_page_size` on at least one axis.
    #[error(
        "atlas item `{id}` ({width}x{height}) cannot fit within max page size {max_page_size} after padding/extrusion"
    )]
    ItemTooLarge {
        /// Item identifier.
        id: String,
        /// Content width in pixels.
        width: u32,
        /// Content height in pixels.
        height: u32,
        /// Configured maximum page dimension.
        max_page_size: u32,
    },
}

/// Deterministic shelf/power-of-two sprite atlas packer.
///
/// Pages are square powers of two that grow up to `max_page_size`; when the next item no longer
/// fits at `max_page_size`, the current page is finalized and a fresh page starts. Every page
/// dimension is a power of two `<= max_page_size`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpriteAtlasPacker {
    /// Transparent padding in pixels around every item.
    pub padding: u32,
    /// Extrusion border in pixels around every item.
    pub extrusion: u32,
    /// Maximum page width/height; must be a nonzero power of two.
    pub max_page_size: u32,
}

impl Default for SpriteAtlasPacker {
    fn default() -> Self {
        Self::new(
            DEFAULT_ATLAS_PADDING,
            DEFAULT_ATLAS_EXTRUSION,
            DEFAULT_ATLAS_MAX_PAGE_SIZE,
        )
    }
}

impl SpriteAtlasPacker {
    /// Creates a packer configuration. Call [`Self::validate`] or [`Self::pack`] to validate it.
    #[must_use]
    pub const fn new(padding: u32, extrusion: u32, max_page_size: u32) -> Self {
        Self {
            padding,
            extrusion,
            max_page_size,
        }
    }

    /// Total border (`padding + extrusion`) reserved on each side of an item.
    ///
    /// # Errors
    ///
    /// Returns [`AtlasPackError::InvalidConfig`] when `padding + extrusion` overflows `u32`.
    pub fn border(&self) -> Result<u32, AtlasPackError> {
        self.padding
            .checked_add(self.extrusion)
            .ok_or(AtlasPackError::InvalidConfig(
                "padding + extrusion overflows u32",
            ))
    }

    /// Validates that `max_page_size` is a nonzero power of two and that the border leaves room
    /// for at least a `1x1` item.
    ///
    /// # Errors
    ///
    /// Returns [`AtlasPackError::InvalidConfig`] on invalid configuration.
    pub fn validate(&self) -> Result<(), AtlasPackError> {
        if !self.max_page_size.is_power_of_two() {
            return Err(AtlasPackError::InvalidConfig(
                "max_page_size must be a nonzero power of two",
            ));
        }
        let border = self.border()?;
        let min_footprint = u64::from(border) * 2 + 1;
        if min_footprint > u64::from(self.max_page_size) {
            return Err(AtlasPackError::InvalidConfig(
                "padding and extrusion leave no room for a 1x1 item",
            ));
        }
        Ok(())
    }

    /// Packs `items` into deterministic power-of-two pages.
    ///
    /// Empty input returns an empty page list. Input order is irrelevant: items are sorted by
    /// footprint height descending, footprint width descending, then id ascending.
    ///
    /// # Errors
    ///
    /// Returns [`AtlasPackError`] for invalid configuration, zero-sized items, duplicate ids, or
    /// items whose padded/extruded footprint exceeds `max_page_size`.
    pub fn pack(&self, items: &[AtlasItem]) -> Result<Vec<AtlasPage>, AtlasPackError> {
        self.validate()?;
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let border = self.border()?;
        let mut seen = BTreeSet::new();
        let mut prepared = Vec::with_capacity(items.len());
        for item in items {
            if item.width == 0 || item.height == 0 {
                return Err(AtlasPackError::ZeroDimension(item.id.clone()));
            }
            if !seen.insert(item.id.as_str()) {
                return Err(AtlasPackError::DuplicateId(item.id.clone()));
            }
            let footprint_width = u64::from(item.width) + 2 * u64::from(border);
            let footprint_height = u64::from(item.height) + 2 * u64::from(border);
            let max = u64::from(self.max_page_size);
            if footprint_width > max || footprint_height > max {
                return Err(AtlasPackError::ItemTooLarge {
                    id: item.id.clone(),
                    width: item.width,
                    height: item.height,
                    max_page_size: self.max_page_size,
                });
            }
            prepared.push(PreparedItem {
                id: item.id.clone(),
                width: item.width,
                height: item.height,
                footprint_width: footprint_width as u32,
                footprint_height: footprint_height as u32,
            });
        }
        prepared.sort_by(|a, b| {
            b.footprint_height
                .cmp(&a.footprint_height)
                .then_with(|| b.footprint_width.cmp(&a.footprint_width))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut pages: Vec<AtlasPage> = Vec::new();
        let mut current_indices: Vec<usize> = Vec::new();
        let mut current_placements: Vec<(u32, u32)> = Vec::new();
        let mut current_size: u32 = 0;

        for (index, item) in prepared.iter().enumerate() {
            if current_indices.is_empty() {
                current_indices.push(index);
                current_placements.push((0, 0));
                current_size = min_page_size(item, self.max_page_size);
                continue;
            }
            let mut candidate = current_indices.clone();
            candidate.push(index);
            if let Some(placements) = shelf_layout(&prepared, &candidate, current_size) {
                current_indices = candidate;
                current_placements = placements;
                continue;
            }
            let mut grown_size = current_size;
            let mut grown: Option<(u32, Vec<(u32, u32)>)> = None;
            while grown_size < self.max_page_size {
                grown_size = grown_size.saturating_mul(2).min(self.max_page_size);
                if let Some(placements) = shelf_layout(&prepared, &candidate, grown_size) {
                    grown = Some((grown_size, placements));
                    break;
                }
            }
            if let Some((size, placements)) = grown {
                current_size = size;
                current_indices = candidate;
                current_placements = placements;
                continue;
            }
            let page_index = pages.len() as u32;
            pages.push(build_page(
                &prepared,
                &current_indices,
                &current_placements,
                current_size,
                border,
                self,
                page_index,
            ));
            current_indices.clear();
            current_placements.clear();
            current_indices.push(index);
            current_placements.push((0, 0));
            current_size = min_page_size(item, self.max_page_size);
        }
        if !current_indices.is_empty() {
            let page_index = pages.len() as u32;
            pages.push(build_page(
                &prepared,
                &current_indices,
                &current_placements,
                current_size,
                border,
                self,
                page_index,
            ));
        }
        Ok(pages)
    }
}

struct PreparedItem {
    id: String,
    width: u32,
    height: u32,
    footprint_width: u32,
    footprint_height: u32,
}

fn min_page_size(item: &PreparedItem, max_page_size: u32) -> u32 {
    item.footprint_width
        .max(item.footprint_height)
        .next_power_of_two()
        .min(max_page_size)
}

fn shelf_layout(items: &[PreparedItem], indices: &[usize], size: u32) -> Option<Vec<(u32, u32)>> {
    let limit = u64::from(size);
    let mut placements = Vec::with_capacity(indices.len());
    let mut x: u64 = 0;
    let mut y: u64 = 0;
    let mut shelf_height: u64 = 0;
    for &index in indices {
        let item = &items[index];
        let width = u64::from(item.footprint_width);
        let height = u64::from(item.footprint_height);
        if width > limit || height > limit {
            return None;
        }
        if x > 0 && x + width > limit {
            y += shelf_height;
            x = 0;
            shelf_height = 0;
        }
        if y + height > limit {
            return None;
        }
        placements.push((x as u32, y as u32));
        x += width;
        shelf_height = shelf_height.max(height);
    }
    Some(placements)
}

fn build_page(
    items: &[PreparedItem],
    indices: &[usize],
    placements: &[(u32, u32)],
    size: u32,
    border: u32,
    packer: &SpriteAtlasPacker,
    page_index: u32,
) -> AtlasPage {
    let mut rects = BTreeMap::new();
    let mut used_area: u64 = 0;
    for (&index, &(x, y)) in indices.iter().zip(placements.iter()) {
        let item = &items[index];
        let rect = AtlasRect::new(x + border, y + border, item.width, item.height);
        used_area = used_area.saturating_add(rect.area());
        rects.insert(item.id.clone(), rect);
    }
    let layout_hash = page_layout_hash(packer, page_index, size, &rects);
    AtlasPage {
        width: size,
        height: size,
        rects,
        used_area,
        layout_hash,
    }
}

fn page_layout_hash(
    packer: &SpriteAtlasPacker,
    page_index: u32,
    size: u32,
    rects: &BTreeMap<String, AtlasRect>,
) -> String {
    let mut hasher = Hasher::new();
    hasher.update(ATLAS_LAYOUT_HASH_DOMAIN);
    hasher.update(&packer.padding.to_le_bytes());
    hasher.update(&packer.extrusion.to_le_bytes());
    hasher.update(&packer.max_page_size.to_le_bytes());
    hasher.update(&page_index.to_le_bytes());
    hasher.update(&size.to_le_bytes());
    hasher.update(&(rects.len() as u64).to_le_bytes());
    for (id, rect) in rects {
        hasher.update(&(id.len() as u64).to_le_bytes());
        hasher.update(id.as_bytes());
        hasher.update(&rect.x.to_le_bytes());
        hasher.update(&rect.y.to_le_bytes());
        hasher.update(&rect.width.to_le_bytes());
        hasher.update(&rect.height.to_le_bytes());
    }
    hasher.finalize().to_hex().to_string()
}
