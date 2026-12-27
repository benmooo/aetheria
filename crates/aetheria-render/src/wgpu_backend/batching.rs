//! Deterministic `RenderSortKey` batching and tilemap instance preparation for `wgpu`.

use aetheria_perception::DrawLayer;

use crate::batch::GpuPrimitiveInstance;
use crate::scene::RenderScene;
use crate::sort_batch::{BatchSortReport, RenderSortKey, SortableDrawItem, sort_and_batch_draws};
use crate::tilemap::TileBatch;

/// Flattens [`TileBatch`] chunks into `DrawLayer::Tiles` GPU instances.
#[must_use]
pub(super) fn tile_batches_to_instances(batches: &[TileBatch]) -> Vec<GpuPrimitiveInstance> {
    let total: usize = batches.iter().map(|b| b.instances.len()).sum();
    let mut out = Vec::with_capacity(total);
    let tile_layer = DrawLayer::Tiles as u32;
    for batch in batches {
        for inst in &batch.instances {
            let mut tile_inst = *inst;
            tile_inst.meta[1] = tile_layer;
            out.push(tile_inst);
        }
    }
    out
}

/// Deterministically sorts `scene` draw instances using [`RenderSortKey`] +
/// [`sort_and_batch_draws`] before GPU vertex buffer upload.
#[must_use]
pub(super) fn prepare_sorted_scene_instances(
    scene: &RenderScene,
) -> (Vec<GpuPrimitiveInstance>, BatchSortReport) {
    let raw: Vec<GpuPrimitiveInstance> =
        if scene.scene_instances.is_empty() && !scene.tilemap_batches.is_empty() {
            tile_batches_to_instances(&scene.tilemap_batches)
        } else {
            scene.scene_instances.clone()
        };

    if raw.is_empty() {
        return (Vec::new(), BatchSortReport::default());
    }

    let items: Vec<SortableDrawItem<GpuPrimitiveInstance>> = raw
        .into_iter()
        .map(|inst| {
            let key: RenderSortKey = RenderScene::sort_key_for_instance(&inst);
            SortableDrawItem::new(key, inst)
        })
        .collect();

    let (batches, report) = sort_and_batch_draws(items);
    let mut sorted = Vec::with_capacity(report.input_count);
    for batch in batches {
        sorted.extend(batch.items);
    }
    (sorted, report)
}
