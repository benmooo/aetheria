//! Deterministic render sort keys and contiguous state-batching for 2D draw calls.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const LAYER_MIN: i32 = -2048;
const LAYER_MAX: i32 = 2047;
const Y_SORT_MIN: i32 = -(1 << 21);
const Y_SORT_MAX: i32 = (1 << 21) - 1;
const MATERIAL_MASK: u16 = 0x1FFF;
const TEXTURE_MASK: u16 = 0x1FFF;
const BLEND_MASK: u8 = 0x0F;

/// Canonical draw-order key sorting back-to-front by layer, Y-depth (in basis points),
/// material, texture, and blend mode.
///
/// `Ord` compares the full lossless tuple `(layer, y_sort_bp, material_id, texture_id, blend_mode)`.
/// [`RenderSortKey::pack_u64`] provides a compact monotonic 64-bit sort key for GPU/bucket keys.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct RenderSortKey {
    /// Coarse render layer (lower draws first / behind higher layers).
    pub layer: i16,
    /// Fixed-point Y-sort depth in basis points (lower Y draws first for top-down 2D).
    pub y_sort_bp: i32,
    /// Pipeline/material identifier for batching.
    pub material_id: u16,
    /// Bound texture/atlas identifier for batching.
    pub texture_id: u16,
    /// Numeric blend mode discriminant (`0..=15` fits un-clamped in [`Self::pack_u64`]).
    pub blend_mode: u8,
}

impl RenderSortKey {
    /// Constructs a new [`RenderSortKey`].
    #[must_use]
    pub const fn new(
        layer: i16,
        y_sort_bp: i32,
        material_id: u16,
        texture_id: u16,
        blend_mode: u8,
    ) -> Self {
        Self {
            layer,
            y_sort_bp,
            material_id,
            texture_id,
            blend_mode,
        }
    }

    /// Packs the key into a monotonic 64-bit unsigned integer preserving sort order:
    /// - bits `52..64` (12 bits): biased `layer` clamped to `-2048..=2047`
    /// - bits `30..52` (22 bits): biased `y_sort_bp` clamped to `-2_097_152..=2_097_151`
    /// - bits `17..30` (13 bits): `material_id` clamped to `0..=8191`
    /// - bits `4..17` (13 bits): `texture_id` clamped to `0..=8191`
    /// - bits `0..4` (4 bits): `blend_mode` clamped to `0..=15`
    #[must_use]
    pub const fn pack_u64(self) -> u64 {
        let layer_i32 = self.layer as i32;
        let clamped_layer = if layer_i32 < LAYER_MIN {
            LAYER_MIN
        } else if layer_i32 > LAYER_MAX {
            LAYER_MAX
        } else {
            layer_i32
        };
        let layer_bits = (clamped_layer - LAYER_MIN) as u64;

        let clamped_y = if self.y_sort_bp < Y_SORT_MIN {
            Y_SORT_MIN
        } else if self.y_sort_bp > Y_SORT_MAX {
            Y_SORT_MAX
        } else {
            self.y_sort_bp
        };
        let y_bits = (clamped_y - Y_SORT_MIN) as u64;

        let mat_bits = if self.material_id > MATERIAL_MASK {
            MATERIAL_MASK as u64
        } else {
            self.material_id as u64
        };
        let tex_bits = if self.texture_id > TEXTURE_MASK {
            TEXTURE_MASK as u64
        } else {
            self.texture_id as u64
        };
        let blend_bits = if self.blend_mode > BLEND_MASK {
            BLEND_MASK as u64
        } else {
            self.blend_mode as u64
        };

        (layer_bits << 52) | (y_bits << 30) | (mat_bits << 17) | (tex_bits << 4) | blend_bits
    }

    /// Returns the batch-compatibility tuple `(layer, material_id, texture_id, blend_mode)`.
    #[must_use]
    pub const fn batch_state(self) -> (i16, u16, u16, u8) {
        (
            self.layer,
            self.material_id,
            self.texture_id,
            self.blend_mode,
        )
    }

    /// Returns the full lossless ordering tuple.
    #[must_use]
    const fn sort_tuple(self) -> (i16, i32, u16, u16, u8) {
        (
            self.layer,
            self.y_sort_bp,
            self.material_id,
            self.texture_id,
            self.blend_mode,
        )
    }
}

impl Ord for RenderSortKey {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.sort_tuple().cmp(&other.sort_tuple())
    }
}

impl PartialOrd for RenderSortKey {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Draw payload paired with its deterministic [`RenderSortKey`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SortableDrawItem<T> {
    /// Sort key determining draw order and batch compatibility.
    pub key: RenderSortKey,
    /// Arbitrary draw payload (sprite command, quad instance, glyph, etc.).
    pub item: T,
}

impl<T> SortableDrawItem<T> {
    /// Constructs a new sortable draw item.
    #[must_use]
    pub const fn new(key: RenderSortKey, item: T) -> Self {
        Self { key, item }
    }
}

/// Contiguous run of draw items sharing compatible GPU pipeline state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DrawBatch<T> {
    /// Shared material/pipeline ID.
    pub material_id: u16,
    /// Shared texture/atlas ID.
    pub texture_id: u16,
    /// Shared blend mode discriminant.
    pub blend_mode: u8,
    /// Shared coarse render layer.
    pub layer: i16,
    /// Ordered items belonging to this batch.
    pub items: Vec<T>,
}

/// Diagnostic summary returned by [`sort_and_batch_draws`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BatchSortReport {
    /// Total number of input draw items processed.
    pub input_count: usize,
    /// Number of merged state batches emitted.
    pub batch_count: usize,
    /// Number of per-item state switches eliminated (`input_count - batch_count`).
    pub state_switches_saved: usize,
}

/// Deterministically stable-sorts `items` by [`RenderSortKey`] and merges contiguous
/// runs sharing identical `(layer, material_id, texture_id, blend_mode)`.
#[must_use]
pub fn sort_and_batch_draws<T>(
    mut items: Vec<SortableDrawItem<T>>,
) -> (Vec<DrawBatch<T>>, BatchSortReport) {
    let input_count = items.len();
    if input_count == 0 {
        return (Vec::new(), BatchSortReport::default());
    }

    items.sort_by_key(|a| a.key);

    let mut batches: Vec<DrawBatch<T>> = Vec::new();
    for entry in items {
        let state = entry.key.batch_state();
        if let Some(last) = batches
            .last_mut()
            .filter(|b| (b.layer, b.material_id, b.texture_id, b.blend_mode) == state)
        {
            last.items.push(entry.item);
        } else {
            batches.push(DrawBatch {
                material_id: entry.key.material_id,
                texture_id: entry.key.texture_id,
                blend_mode: entry.key.blend_mode,
                layer: entry.key.layer,
                items: vec![entry.item],
            });
        }
    }

    let batch_count = batches.len();
    let report = BatchSortReport {
        input_count,
        batch_count,
        state_switches_saved: input_count.saturating_sub(batch_count),
    };
    (batches, report)
}
