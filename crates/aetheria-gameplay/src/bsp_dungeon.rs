//! Deterministic binary space partitioning (BSP) dungeon generator.
//!
//! Rooms are carved inside the leaves of a recursively split root rectangle and
//! connected bottom-up by L-shaped corridors between sibling subtrees. All
//! randomness comes from an internal `SplitMix64` stream seeded by
//! [`BspDungeonConfig::seed`], so identical configs always produce identical
//! dungeons, tile grids, and content hashes.

use aetheria_math::StateHasher;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::GameplayError;

/// Maximum allowed dungeon width or height in tiles.
const MAX_DIMENSION: u32 = 256;

/// Tile kind stored in a [`BspDungeon`] grid.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BspTile {
    /// Solid wall (not walkable).
    Wall,
    /// Room interior floor (walkable).
    Floor,
    /// Corridor path between rooms (walkable).
    Corridor,
    /// Doorway tile (walkable).
    Door,
}

impl BspTile {
    /// Returns `true` when an agent may walk on this tile.
    #[inline]
    #[must_use]
    pub const fn is_walkable(self) -> bool {
        !matches!(self, Self::Wall)
    }

    /// Returns the canonical lowercase name of this tile kind.
    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wall => "wall",
            Self::Floor => "floor",
            Self::Corridor => "corridor",
            Self::Door => "door",
        }
    }
}

/// Integer tile coordinate (`x` right, `y` down).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BspPoint {
    /// Column index.
    pub x: u32,
    /// Row index.
    pub y: u32,
}

/// A rectangular carved room within a BSP leaf.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BspRoom {
    /// Stable room identifier (index in [`BspDungeon::rooms`]).
    pub id: u32,
    /// Left tile column of the room rectangle.
    pub x: u32,
    /// Top tile row of the room rectangle.
    pub y: u32,
    /// Room width in tiles.
    pub width: u32,
    /// Room height in tiles.
    pub height: u32,
    /// Room center point used for corridor endpoints.
    pub center: BspPoint,
}

/// A corridor connecting two rooms through an L-shaped path of waypoints.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BspCorridor {
    /// Identifier of the source room.
    pub from_room: u32,
    /// Identifier of the destination room.
    pub to_room: u32,
    /// Path points: start center, optional corner, destination center.
    pub waypoints: Vec<BspPoint>,
}

/// Configuration for [`BspDungeonGenerator`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BspDungeonConfig {
    /// Dungeon width in tiles (`1..=256`).
    pub width: u32,
    /// Dungeon height in tiles (`1..=256`).
    pub height: u32,
    /// Seed for the internal deterministic PRNG.
    pub seed: u64,
    /// Minimum leaf rectangle edge length on either axis.
    pub min_leaf_size: u32,
    /// Maximum BSP recursion depth (`0` produces a single root leaf).
    pub max_depth: u32,
    /// Inset between a leaf boundary and its room on every side.
    pub room_margin: u32,
    /// Minimum room width and height in tiles.
    pub min_room_size: u32,
}

impl BspDungeonConfig {
    /// Creates a config with sensible BSP defaults for the given dimensions and seed.
    #[must_use]
    pub fn new(width: u32, height: u32, seed: u64) -> Self {
        Self {
            width,
            height,
            seed,
            ..Self::default()
        }
    }

    /// Validates all configuration invariants.
    pub fn validate(&self) -> Result<(), GameplayError> {
        const DIM_RANGE: &str = "must be in 1..=256";
        const ROOM_FIT: &str = "must be >= min_room_size + 2 * room_margin";
        if !(1..=MAX_DIMENSION).contains(&self.width) {
            return Err(invalid("bsp_dungeon.width", DIM_RANGE));
        }
        if !(1..=MAX_DIMENSION).contains(&self.height) {
            return Err(invalid("bsp_dungeon.height", DIM_RANGE));
        }
        if self.min_room_size == 0 {
            return Err(invalid("bsp_dungeon.min_room_size", "must be >= 1"));
        }
        let margin_twice = self
            .room_margin
            .checked_mul(2)
            .ok_or_else(|| invalid("bsp_dungeon.room_margin", "must not overflow"))?;
        let required = self
            .min_room_size
            .checked_add(margin_twice)
            .ok_or_else(|| invalid("bsp_dungeon.min_room_size", "must not overflow"))?;
        if self.min_leaf_size < required {
            return Err(invalid("bsp_dungeon.min_leaf_size", ROOM_FIT));
        }
        if self.width < required {
            return Err(invalid("bsp_dungeon.width", ROOM_FIT));
        }
        if self.height < required {
            return Err(invalid("bsp_dungeon.height", ROOM_FIT));
        }
        Ok(())
    }
}

impl Default for BspDungeonConfig {
    fn default() -> Self {
        Self {
            width: 64,
            height: 48,
            seed: 1,
            min_leaf_size: 10,
            max_depth: 4,
            room_margin: 1,
            min_room_size: 4,
        }
    }
}

/// Generated deterministic dungeon layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BspDungeon {
    /// Dungeon width in tiles.
    pub width: u32,
    /// Dungeon height in tiles.
    pub height: u32,
    /// Seed used to generate this dungeon.
    pub seed: u64,
    /// Rooms sorted by center in row-major order.
    pub rooms: Vec<BspRoom>,
    /// Corridors connecting sibling subtrees.
    pub corridors: Vec<BspCorridor>,
    /// Row-major tile grid (`len == width * height`).
    pub tiles: Vec<BspTile>,
    /// Entry point (first room center).
    pub entry: BspPoint,
    /// Exit point (last room center).
    pub exit: BspPoint,
    /// Lowercase 64-character hexadecimal content hash.
    pub hash: String,
}

impl BspDungeon {
    /// Returns the tile at `(x, y)`, or `None` when out of bounds.
    #[inline]
    #[must_use]
    pub fn tile(&self, x: u32, y: u32) -> Option<BspTile> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        self.tiles.get(idx).copied()
    }

    /// Returns `true` when `(x, y)` is in bounds and walkable.
    #[inline]
    #[must_use]
    pub fn is_walkable(&self, x: u32, y: u32) -> bool {
        self.tile(x, y).is_some_and(BspTile::is_walkable)
    }

    /// Counts all walkable tiles in the grid.
    #[must_use]
    pub fn walkable_count(&self) -> u32 {
        let count = self.tiles.iter().filter(|t| t.is_walkable()).count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }
}

/// Deterministic BSP dungeon generator.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct BspDungeonGenerator;

impl BspDungeonGenerator {
    /// Generates a deterministic dungeon for `config`.
    pub fn generate(config: &BspDungeonConfig) -> Result<BspDungeon, GameplayError> {
        config.validate()?;
        let dungeon = BspBuilder::new(config).build(config);
        if dungeon.rooms.is_empty() {
            return Err(invalid("bsp_dungeon", "configuration produced no rooms"));
        }
        Ok(dungeon)
    }
}

fn invalid(field: &str, reason: impl Into<String>) -> GameplayError {
    GameplayError::InvalidConfig {
        field: field.to_string(),
        reason: reason.into(),
    }
}

/// Internal deterministic `SplitMix64` PRNG.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(Self::GAMMA);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a uniform-enough value in `lo..=hi` (requires `lo <= hi`).
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        if lo >= hi {
            return lo;
        }
        let span = u64::from(hi - lo) + 1;
        lo + (self.next_u64() % span) as u32
    }
}

#[derive(Copy, Clone, Debug)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
}

struct TreeNode {
    rect: Rect,
    left: Option<usize>,
    right: Option<usize>,
    room: Option<usize>,
}

struct BspBuilder {
    rng: SplitMix64,
    width: u32,
    nodes: Vec<TreeNode>,
    rooms: Vec<BspRoom>,
    corridors: Vec<BspCorridor>,
    tiles: Vec<BspTile>,
}

impl BspBuilder {
    fn new(config: &BspDungeonConfig) -> Self {
        let len = (config.width as usize) * (config.height as usize);
        let root = Rect::new(0, 0, config.width, config.height);
        Self {
            rng: SplitMix64::new(config.seed),
            width: config.width,
            nodes: vec![TreeNode {
                rect: root,
                left: None,
                right: None,
                room: None,
            }],
            rooms: Vec::new(),
            corridors: Vec::new(),
            tiles: vec![BspTile::Wall; len],
        }
    }

    fn build(mut self, config: &BspDungeonConfig) -> BspDungeon {
        self.split_node(0, 0, config);
        self.place_rooms(config);
        self.sort_rooms();
        self.carve_rooms();
        let _ = self.connect_node(0);
        self.place_doors();
        let entry = self
            .rooms
            .first()
            .map_or(BspPoint { x: 0, y: 0 }, |room| room.center);
        let exit = self.rooms.last().map_or(entry, |room| room.center);
        let hash = compute_hash(
            self.width,
            config.height,
            config.seed,
            &self.rooms,
            &self.corridors,
            &self.tiles,
        );
        BspDungeon {
            width: self.width,
            height: config.height,
            seed: config.seed,
            rooms: self.rooms,
            corridors: self.corridors,
            tiles: self.tiles,
            entry,
            exit,
            hash,
        }
    }

    fn split_node(&mut self, idx: usize, depth: u32, config: &BspDungeonConfig) {
        if depth >= config.max_depth {
            return;
        }
        let rect = self.nodes[idx].rect;
        let can_x = rect.w >= config.min_leaf_size.saturating_mul(2);
        let can_y = rect.h >= config.min_leaf_size.saturating_mul(2);
        let split_x = match (can_x, can_y) {
            (true, true) => {
                if rect.w != rect.h {
                    rect.w > rect.h
                } else {
                    depth.is_multiple_of(2)
                }
            }
            (true, false) => true,
            (false, true) => false,
            (false, false) => return,
        };
        let (left_rect, right_rect) = if split_x {
            let min = config.min_leaf_size;
            let offset = self.rng.range(min, rect.w - min);
            (
                Rect::new(rect.x, rect.y, offset, rect.h),
                Rect::new(rect.x + offset, rect.y, rect.w - offset, rect.h),
            )
        } else {
            let min = config.min_leaf_size;
            let offset = self.rng.range(min, rect.h - min);
            (
                Rect::new(rect.x, rect.y, rect.w, offset),
                Rect::new(rect.x, rect.y + offset, rect.w, rect.h - offset),
            )
        };
        let left_idx = self.nodes.len();
        self.nodes.push(TreeNode {
            rect: left_rect,
            left: None,
            right: None,
            room: None,
        });
        let right_idx = self.nodes.len();
        self.nodes.push(TreeNode {
            rect: right_rect,
            left: None,
            right: None,
            room: None,
        });
        self.nodes[idx].left = Some(left_idx);
        self.nodes[idx].right = Some(right_idx);
        self.split_node(left_idx, depth + 1, config);
        self.split_node(right_idx, depth + 1, config);
    }

    fn place_rooms(&mut self, config: &BspDungeonConfig) {
        let margin = config.room_margin;
        let margin_twice = margin.saturating_mul(2);
        for idx in 0..self.nodes.len() {
            if self.nodes[idx].left.is_some() {
                continue;
            }
            let rect = self.nodes[idx].rect;
            let inner_w = rect.w.saturating_sub(margin_twice);
            let inner_h = rect.h.saturating_sub(margin_twice);
            if inner_w < config.min_room_size || inner_h < config.min_room_size {
                continue;
            }
            let slack_w = inner_w - config.min_room_size;
            let slack_h = inner_h - config.min_room_size;
            let room_w = config.min_room_size + self.rng.range(0, slack_w);
            let room_h = config.min_room_size + self.rng.range(0, slack_h);
            let off_x = self.rng.range(0, inner_w - room_w);
            let off_y = self.rng.range(0, inner_h - room_h);
            let x = rect.x + margin + off_x;
            let y = rect.y + margin + off_y;
            let center = BspPoint {
                x: x + room_w / 2,
                y: y + room_h / 2,
            };
            let id = self.rooms.len() as u32;
            let room = BspRoom {
                id,
                x,
                y,
                width: room_w,
                height: room_h,
                center,
            };
            self.rooms.push(room);
            self.nodes[idx].room = Some(id as usize);
        }
    }

    fn sort_rooms(&mut self) {
        self.rooms
            .sort_by_key(|r| (r.center.y, r.center.x, r.y, r.x));
        let mut remap = vec![0usize; self.rooms.len()];
        for (new_id, room) in self.rooms.iter_mut().enumerate() {
            remap[room.id as usize] = new_id;
            room.id = new_id as u32;
        }
        for node in &mut self.nodes {
            if let Some(old_id) = node.room {
                node.room = Some(remap[old_id]);
            }
        }
    }

    fn carve_rooms(&mut self) {
        let width = self.width;
        for idx in 0..self.rooms.len() {
            let room = self.rooms[idx];
            for y in room.y..room.y + room.height {
                for x in room.x..room.x + room.width {
                    let tile_idx = (y as usize) * (width as usize) + (x as usize);
                    self.tiles[tile_idx] = BspTile::Floor;
                }
            }
        }
    }

    fn connect_node(&mut self, idx: usize) -> Option<u32> {
        let (left, right) = match (self.nodes[idx].left, self.nodes[idx].right) {
            (Some(left), Some(right)) => (left, right),
            _ => return self.nodes[idx].room.map(|room| room as u32),
        };
        let from = self.connect_node(left);
        let to = self.connect_node(right);
        match (from, to) {
            (Some(a), Some(b)) if a != b => {
                self.add_corridor(a, b);
                Some(a)
            }
            (Some(a), _) => Some(a),
            (None, b) => b,
        }
    }

    fn add_corridor(&mut self, from_room: u32, to_room: u32) {
        let a = self.rooms[from_room as usize].center;
        let b = self.rooms[to_room as usize].center;
        if a == b {
            return;
        }
        let waypoints = if a.x == b.x || a.y == b.y {
            vec![a, b]
        } else {
            let corner = if self.rng.next_u64() & 1 == 0 {
                BspPoint { x: b.x, y: a.y }
            } else {
                BspPoint { x: a.x, y: b.y }
            };
            vec![a, corner, b]
        };
        for pair in waypoints.windows(2) {
            carve_line(&mut self.tiles, self.width, pair[0], pair[1]);
        }
        self.corridors.push(BspCorridor {
            from_room,
            to_room,
            waypoints,
        });
    }

    fn place_doors(&mut self) {
        let w = self.width as usize;
        let h = self.tiles.len() / w;
        let at = |x: isize, y: isize, tile: BspTile| {
            (x >= 0 && y >= 0 && x < w as isize && y < h as isize)
                .then(|| self.tiles[y as usize * w + x as usize] == tile)
                .is_some_and(|matches| matches)
        };
        let mut doors = Vec::new();
        for (idx, &tile) in self.tiles.iter().enumerate() {
            let (x, y) = ((idx % w) as isize, (idx / w) as isize);
            if tile != BspTile::Corridor {
                continue;
            }
            let (fl, fr) = (at(x - 1, y, BspTile::Floor), at(x + 1, y, BspTile::Floor));
            let (fu, fd) = (at(x, y - 1, BspTile::Floor), at(x, y + 1, BspTile::Floor));
            let (wl, wr) = (at(x - 1, y, BspTile::Wall), at(x + 1, y, BspTile::Wall));
            let (wu, wd) = (at(x, y - 1, BspTile::Wall), at(x, y + 1, BspTile::Wall));
            if ((fl != fr) && wu && wd) || ((fu != fd) && wl && wr) {
                doors.push(idx);
            }
        }
        for idx in doors {
            self.tiles[idx] = BspTile::Door;
        }
    }
}

fn carve_line(tiles: &mut [BspTile], width: u32, a: BspPoint, b: BspPoint) {
    let width_usize = width as usize;
    if a.y == b.y {
        let (lo, hi) = if a.x <= b.x { (a.x, b.x) } else { (b.x, a.x) };
        for x in lo..=hi {
            let idx = (a.y as usize) * width_usize + (x as usize);
            if tiles[idx] == BspTile::Wall {
                tiles[idx] = BspTile::Corridor;
            }
        }
    } else {
        let (lo, hi) = if a.y <= b.y { (a.y, b.y) } else { (b.y, a.y) };
        for y in lo..=hi {
            let idx = (y as usize) * width_usize + (a.x as usize);
            if tiles[idx] == BspTile::Wall {
                tiles[idx] = BspTile::Corridor;
            }
        }
    }
}

fn compute_hash(
    width: u32,
    height: u32,
    seed: u64,
    rooms: &[BspRoom],
    corridors: &[BspCorridor],
    tiles: &[BspTile],
) -> String {
    let mut h = StateHasher::new();
    h.update_u32(width).update_u32(height).update_u64(seed);
    h.update_u32(rooms.len() as u32);
    for r in rooms {
        for v in [r.id, r.x, r.y, r.width, r.height, r.center.x, r.center.y] {
            h.update_u32(v);
        }
    }
    h.update_u32(corridors.len() as u32);
    for c in corridors {
        h.update_u32(c.from_room)
            .update_u32(c.to_room)
            .update_u32(c.waypoints.len() as u32);
        for p in &c.waypoints {
            h.update_u32(p.x).update_u32(p.y);
        }
    }
    h.update_u32(tiles.len() as u32);
    for t in tiles {
        h.update_u8(t.as_str().as_bytes()[0]);
    }
    h.finalize().to_hex()
}
