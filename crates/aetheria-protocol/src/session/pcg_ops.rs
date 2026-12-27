//! `pcg.generate` deterministic WFC/BSP handler on [`SessionManager`].

use std::collections::{BTreeMap, VecDeque};

use aetheria_gameplay::bsp_dungeon::{BspDungeonConfig, BspDungeonGenerator};
use aetheria_spec::wfc::{Wfc2D, Wfc2DConfig};

use super::SessionManager;
use crate::commands::{
    PcgGenerateParams, PcgGenerateResult, PcgGenerationMetadata, PcgReachability,
};
use crate::error::ProtocolError;

impl SessionManager {
    pub(super) fn pcg_generate(
        &self,
        p: PcgGenerateParams,
    ) -> Result<PcgGenerateResult, ProtocolError> {
        let algorithm = p.algorithm.trim().to_ascii_lowercase();
        match algorithm.as_str() {
            "wfc" | "wfc_2d" | "wfc2d" => self.pcg_generate_wfc(p),
            "bsp" | "bsp_dungeon" | "bspdungeon" => self.pcg_generate_bsp(p),
            other => Err(ProtocolError::invalid_params(format!(
                "Unknown pcg.generate algorithm `{other}` (expected `wfc_2d` or `bsp_dungeon`)"
            ))),
        }
    }

    fn pcg_generate_wfc(&self, p: PcgGenerateParams) -> Result<PcgGenerateResult, ProtocolError> {
        let rules = p.rules.ok_or_else(|| {
            ProtocolError::invalid_params("pcg.generate WFC requires a non-empty `rules` array")
        })?;
        if rules.is_empty() {
            return Err(ProtocolError::invalid_params(
                "pcg.generate WFC requires a non-empty `rules` array",
            ));
        }
        let walkable_lookup: BTreeMap<String, bool> = rules
            .iter()
            .map(|rule| (rule.name.clone(), rule.walkable))
            .collect();
        let config = Wfc2DConfig {
            width: p.width,
            height: p.height,
            seed: p.seed,
            max_backtracks: p.max_backtracks.unwrap_or(256),
            boundary: p.boundary,
            rules,
        };
        let output = Wfc2D::generate(&config)
            .map_err(|err| ProtocolError::invalid_params(err.to_string()))?;
        let width = output.width;
        let height = output.height;
        let walkable: Vec<bool> = output
            .tiles
            .iter()
            .map(|name| walkable_lookup.get(name).copied().unwrap_or(false))
            .collect();
        let cells = walkable_cells(width, height, &walkable);
        let entry_xy = cells.first().copied();
        let exit_xy = cells.last().copied();
        let reachability = evaluate_reachability(
            width,
            height,
            &walkable,
            entry_xy,
            exit_xy,
            p.verify_reachability,
        );
        let metadata = PcgGenerationMetadata {
            backtracks: output.backtracks,
            iterations: output.iterations,
            room_count: 0,
            corridor_count: 0,
        };
        Ok(PcgGenerateResult {
            algorithm: "wfc_2d".to_string(),
            seed: p.seed,
            width,
            height,
            tiles: output.tiles,
            walkable,
            solved: output.solved,
            rooms: Vec::new(),
            corridors: Vec::new(),
            entry: entry_xy.map(|(x, y)| [x, y]),
            exit: exit_xy.map(|(x, y)| [x, y]),
            reachability,
            hash: output.hash,
            metadata,
        })
    }

    fn pcg_generate_bsp(&self, p: PcgGenerateParams) -> Result<PcgGenerateResult, ProtocolError> {
        let mut config = BspDungeonConfig::new(p.width, p.height, p.seed);
        if let Some(value) = p.min_leaf_size {
            config.min_leaf_size = value;
        }
        if let Some(value) = p.max_depth {
            config.max_depth = value;
        }
        if let Some(value) = p.room_margin {
            config.room_margin = value;
        }
        if let Some(value) = p.min_room_size {
            config.min_room_size = value;
        }
        let dungeon = BspDungeonGenerator::generate(&config)
            .map_err(|err| ProtocolError::invalid_params(err.to_string()))?;
        let width = dungeon.width;
        let height = dungeon.height;
        let tiles: Vec<String> = dungeon
            .tiles
            .iter()
            .map(|tile| tile.as_str().to_string())
            .collect();
        let walkable: Vec<bool> = dungeon
            .tiles
            .iter()
            .map(|tile| tile.is_walkable())
            .collect();
        let entry_xy = Some((dungeon.entry.x, dungeon.entry.y));
        let exit_xy = Some((dungeon.exit.x, dungeon.exit.y));
        let reachability = evaluate_reachability(
            width,
            height,
            &walkable,
            entry_xy,
            exit_xy,
            p.verify_reachability,
        );
        let metadata = PcgGenerationMetadata {
            backtracks: 0,
            iterations: 0,
            room_count: dungeon.rooms.len(),
            corridor_count: dungeon.corridors.len(),
        };
        Ok(PcgGenerateResult {
            algorithm: "bsp_dungeon".to_string(),
            seed: p.seed,
            width,
            height,
            tiles,
            walkable,
            solved: true,
            rooms: dungeon.rooms,
            corridors: dungeon.corridors,
            entry: entry_xy.map(|(x, y)| [x, y]),
            exit: exit_xy.map(|(x, y)| [x, y]),
            reachability,
            hash: dungeon.hash,
            metadata,
        })
    }
}

fn walkable_cells(width: u32, height: u32, walkable: &[bool]) -> Vec<(u32, u32)> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let w = width as usize;
    walkable
        .iter()
        .enumerate()
        .filter(|(_, is_walkable)| **is_walkable)
        .map(|(idx, _)| ((idx % w) as u32, (idx / w) as u32))
        .collect()
}

fn bfs_visited(width: u32, height: u32, walkable: &[bool], start: (u32, u32)) -> Vec<bool> {
    let mut visited = vec![false; walkable.len()];
    if width == 0 || height == 0 || start.0 >= width || start.1 >= height {
        return visited;
    }
    let w = width as usize;
    let start_idx = start.1 as usize * w + start.0 as usize;
    if !walkable.get(start_idx).copied().unwrap_or(false) {
        return visited;
    }
    let mut queue = VecDeque::new();
    visited[start_idx] = true;
    queue.push_back(start);
    while let Some((x, y)) = queue.pop_front() {
        for (dx, dy) in [(0i32, -1i32), (1, 0), (0, 1), (-1, 0)] {
            let Some(nx) = x.checked_add_signed(dx) else {
                continue;
            };
            let Some(ny) = y.checked_add_signed(dy) else {
                continue;
            };
            if nx >= width || ny >= height {
                continue;
            }
            let idx = ny as usize * w + nx as usize;
            if visited[idx] || !walkable.get(idx).copied().unwrap_or(false) {
                continue;
            }
            visited[idx] = true;
            queue.push_back((nx, ny));
        }
    }
    visited
}

fn evaluate_reachability(
    width: u32,
    height: u32,
    walkable: &[bool],
    entry: Option<(u32, u32)>,
    exit: Option<(u32, u32)>,
    check: bool,
) -> PcgReachability {
    let walkable_tiles = walkable.iter().filter(|is_walkable| **is_walkable).count() as u32;
    if !check {
        return PcgReachability {
            checked: false,
            reachable: true,
            walkable_tiles,
            reachable_tiles: 0,
            entry_reachable_exit: false,
            isolated_walkable_tiles: 0,
        };
    }
    let Some(entry_cell) = entry else {
        return PcgReachability {
            checked: true,
            reachable: false,
            walkable_tiles,
            reachable_tiles: 0,
            entry_reachable_exit: false,
            isolated_walkable_tiles: 0,
        };
    };
    let visited = bfs_visited(width, height, walkable, entry_cell);
    let reachable_tiles = visited.iter().filter(|is_visited| **is_visited).count() as u32;
    let entry_reachable_exit = exit.is_some_and(|(ex, ey)| {
        if ex >= width || ey >= height {
            return false;
        }
        let idx = ey as usize * width as usize + ex as usize;
        visited.get(idx).copied().unwrap_or(false)
    });
    let isolated_walkable_tiles = walkable_tiles.saturating_sub(reachable_tiles);
    let reachable = walkable_tiles > 0 && isolated_walkable_tiles == 0 && entry_reachable_exit;
    PcgReachability {
        checked: true,
        reachable,
        walkable_tiles,
        reachable_tiles,
        entry_reachable_exit,
        isolated_walkable_tiles,
    }
}
