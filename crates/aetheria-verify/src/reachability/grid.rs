//! Tile classifiers, bitmask allocation, and Minkowski corridor clearance checking.

use std::collections::BTreeMap;

use aetheria_spec::CompiledLevel;

use super::types::{ClearanceIssue, MAX_BITMASK_ITEMS};
use crate::error::VerifyError;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(super) enum TileKind<'a> {
    Wall,
    Walkable,
    LockedDoor(&'a str),
    OneWay(&'static str),
}

pub(super) fn classify_tile(tag: &str) -> TileKind<'_> {
    if tag == "wall_solid" || tag.starts_with("wall") || tag == "void" || tag == "pit" {
        return TileKind::Wall;
    }
    if let Some(key) = tag.strip_prefix("door_locked:") {
        return TileKind::LockedDoor(key);
    }
    if let Some(dir) = tag.strip_prefix("one_way:") {
        return match dir {
            "north" | "n" => TileKind::OneWay("north"),
            "south" | "s" => TileKind::OneWay("south"),
            "east" | "e" => TileKind::OneWay("east"),
            "west" | "w" => TileKind::OneWay("west"),
            _ => TileKind::Wall,
        };
    }
    TileKind::Walkable
}

pub(super) fn extract_key_id(tag: &str) -> Option<&str> {
    if let Some(k) = tag.strip_prefix("spawn:key_") {
        return Some(tag.strip_prefix("spawn:").unwrap_or(k));
    }
    if let Some(k) = tag.strip_prefix("key:") {
        return Some(k);
    }
    None
}

pub(super) fn extract_switch_id(tag: &str) -> Option<&str> {
    tag.strip_prefix("switch:")
}

pub(super) fn is_exit_tile(tag: &str, level: &CompiledLevel) -> bool {
    tag == "door_exit"
        || tag == level.exit
        || tag
            .strip_prefix("door:")
            .is_some_and(|name| name == level.exit)
}

pub(super) fn alloc_bit(
    map: &mut BTreeMap<String, u64>,
    name: &str,
    kind: &'static str,
) -> Result<u64, VerifyError> {
    if let Some(&bit) = map.get(name) {
        return Ok(bit);
    }
    let idx = map.len();
    if idx >= MAX_BITMASK_ITEMS {
        return Err(VerifyError::SolverLimit(format!(
            "exceeded max {MAX_BITMASK_ITEMS} distinct {kind}s"
        )));
    }
    let bit = 1_u64 << idx;
    map.insert(name.to_string(), bit);
    Ok(bit)
}

pub(super) fn sample_region(
    map: &[Option<usize>],
    w: usize,
    h: usize,
    x: isize,
    y: isize,
) -> Option<usize> {
    if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
        return None;
    }
    map[y as usize * w + x as usize]
}

pub(super) fn check_corridor_clearance(
    level: &CompiledLevel,
    player_diameter: f32,
) -> Vec<ClearanceIssue> {
    let w = level.width as usize;
    let h = level.height as usize;
    let tile_px = level.tile_size as f32;
    let required_width = player_diameter * level.player_clearance_margin;
    let mut issues = Vec::new();

    let is_solid = |x: isize, y: isize| -> bool {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            return true;
        }
        matches!(
            classify_tile(&level.tiles[y as usize * w + x as usize]),
            TileKind::Wall
        )
    };

    for row in 0..h {
        for col in 0..w {
            if is_solid(col as isize, row as isize) {
                continue;
            }
            // Check horizontal corridor bottleneck (walls directly above and below).
            let mut v_span = 1usize;
            let mut ry = row as isize - 1;
            while !is_solid(col as isize, ry) {
                v_span += 1;
                ry -= 1;
            }
            let mut ry2 = row as isize + 1;
            while !is_solid(col as isize, ry2) {
                v_span += 1;
                ry2 += 1;
            }
            let bounded_v = is_solid(col as isize, row as isize - 1)
                && is_solid(col as isize, row as isize + 1);

            // Check vertical corridor bottleneck (walls directly left and right).
            let mut h_span = 1usize;
            let mut rx = col as isize - 1;
            while !is_solid(rx, row as isize) {
                h_span += 1;
                rx -= 1;
            }
            let mut rx2 = col as isize + 1;
            while !is_solid(rx2, row as isize) {
                h_span += 1;
                rx2 += 1;
            }
            let bounded_h = is_solid(col as isize - 1, row as isize)
                && is_solid(col as isize + 1, row as isize);

            let mut narrowest: Option<f32> = None;
            if bounded_v {
                let width = v_span as f32 * tile_px;
                if width < required_width {
                    narrowest = Some(width);
                }
            }
            if bounded_h {
                let width = h_span as f32 * tile_px;
                if width < required_width {
                    narrowest = Some(narrowest.map_or(width, |m| m.min(width)));
                }
            }

            if let Some(measured_width) = narrowest {
                issues.push(ClearanceIssue {
                    x: col as u32,
                    y: row as u32,
                    measured_width,
                    required_width,
                    detail: format!(
                        "corridor at ({col}, {row}) width {measured_width:.2} < required {required_width:.2}"
                    ),
                });
            }
        }
    }

    issues
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(super) enum PlatformerTile<'a> {
    Solid,
    Void,
    OneWayUp,
    Hazard,
    Air,
    LockedDoor(&'a str),
    SwitchGate(&'a str),
}

pub(super) fn classify_platformer_tile(tag: &str) -> PlatformerTile<'_> {
    if tag == "void" || tag == "pit" {
        return PlatformerTile::Void;
    }
    if tag == "one_way_platform"
        || tag == "platform_one_way"
        || tag == "one_way:up"
        || tag == "one_way:north"
        || tag == "one_way:n"
    {
        return PlatformerTile::OneWayUp;
    }
    if tag == "spike"
        || tag == "spike_hazard"
        || tag.starts_with("spike:")
        || tag.starts_with("hazard:")
    {
        return PlatformerTile::Hazard;
    }
    if let Some(key) = tag.strip_prefix("door_locked:") {
        return PlatformerTile::LockedDoor(key);
    }
    if let Some(sw) = tag
        .strip_prefix("gate_switch:")
        .or_else(|| tag.strip_prefix("door_switch:"))
    {
        return PlatformerTile::SwitchGate(sw);
    }
    if tag == "wall_solid" || tag.starts_with("wall") {
        return PlatformerTile::Solid;
    }
    PlatformerTile::Air
}

pub(super) fn extract_shard_label(tag: &str, col: usize, row: usize) -> Option<String> {
    if tag == "shard" || tag == "spawn:shard" || tag == "collectible:shard" {
        return Some(format!("shard_{col}_{row}"));
    }
    if let Some(name) = tag.strip_prefix("shard:") {
        return Some(name.to_string());
    }
    if let Some(name) = tag.strip_prefix("spawn:shard_") {
        return Some(format!("shard_{name}"));
    }
    if let Some(name) = tag.strip_prefix("objective:") {
        return Some(name.to_string());
    }
    None
}
