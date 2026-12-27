//! Deterministic 2D Wave Function Collapse ([`Wfc2D`]).
//!
//! The solver tracks a per-cell domain bitmask, enforces directional adjacency
//! constraints with AC-3 style arc consistency propagation, picks the
//! minimum-remaining-values cell (lowest index tie-break), and chooses a tile
//! using a weighted draw from an internal SplitMix64 PRNG seeded from
//! [`Wfc2DConfig::seed`]. Contradictions trigger trail-based backtracking up to
//! [`Wfc2DConfig::max_backtracks`].
//!
//! Everything is deterministic: no clocks, no OS randomness, no hash-map
//! iteration. Rules are sorted by tile name internally so the result is
//! independent of the order of [`Wfc2DConfig::rules`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum supported grid dimension (width or height).
const MAX_WFC_DIM: u32 = 256;

/// Maximum supported number of tile rules (fits in a `u64` domain bitmask).
const MAX_WFC_TILES: usize = 64;

/// Maximum accepted [`Wfc2DConfig::max_backtracks`] budget.
const MAX_WFC_BACKTRACKS: u32 = 1_000_000;

/// Domain separator for [`Wfc2DOutput::hash`].
const WFC_HASH_DOMAIN: &[u8] = b"aetheria.wfc2d.v1";

fn default_weight() -> u32 {
    1
}

fn default_walkable() -> bool {
    true
}

fn default_max_backtracks() -> u32 {
    256
}

/// One tile rule with directional allowed-neighbor tile names.
///
/// Directions are absolute grid directions: `north` is `y - 1`, `east` is
/// `x + 1`, `south` is `y + 1`, `west` is `x - 1`. Neighbor names must exist
/// in the rule set and each list must not contain duplicates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WfcTileRule {
    /// Unique, non-empty tile name.
    pub name: String,
    /// Allowed neighbor tile names to the north (`y - 1`).
    pub north: Vec<String>,
    /// Allowed neighbor tile names to the east (`y` same, `x + 1`).
    pub east: Vec<String>,
    /// Allowed neighbor tile names to the south (`y + 1`).
    pub south: Vec<String>,
    /// Allowed neighbor tile names to the west (`x - 1`).
    pub west: Vec<String>,
    /// Selection weight; defaults to `1`. `0` is rejected as invalid.
    #[serde(default = "default_weight")]
    pub weight: u32,
    /// Whether the tile counts as walkable; defaults to `true`.
    #[serde(default = "default_walkable")]
    pub walkable: bool,
}

/// Configuration for a deterministic [`Wfc2D::generate`] run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Wfc2DConfig {
    /// Grid width in cells (`1..=256`).
    pub width: u32,
    /// Grid height in cells (`1..=256`).
    pub height: u32,
    /// Seed for the internal SplitMix64 PRNG.
    pub seed: u64,
    /// Maximum number of backtracks allowed before giving up; defaults to `256`.
    #[serde(default = "default_max_backtracks")]
    pub max_backtracks: u32,
    /// Optional tile name forced on every border cell.
    #[serde(default)]
    pub boundary: Option<String>,
    /// Tile rules; must be non-empty with unique names.
    pub rules: Vec<WfcTileRule>,
}

/// Result of a [`Wfc2D::generate`] run.
///
/// When the solver exhausts its backtrack budget the output has `solved == false`,
/// `tiles` filled with empty strings (`width * height` entries), and
/// `walkable_count == 0`. When `solved == true`, `tiles` is row-major with
/// `width * height` non-empty tile names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Wfc2DOutput {
    /// Grid width in cells.
    pub width: u32,
    /// Grid height in cells.
    pub height: u32,
    /// Seed used for generation.
    pub seed: u64,
    /// Row-major tile names (`width * height` entries).
    pub tiles: Vec<String>,
    /// Whether a complete valid assignment was found.
    pub solved: bool,
    /// Number of backtracks performed during search.
    pub backtracks: u32,
    /// Number of cell assignment attempts (including alternative retries).
    pub iterations: u32,
    /// Number of cells assigned a walkable tile (`0` when unsolved).
    pub walkable_count: u32,
    /// Lowercase 64-char BLAKE3 hex hash over canonical dimensions/seed/tiles.
    pub hash: String,
}

/// Errors produced by [`Wfc2D::generate`].
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum WfcError {
    /// Configuration field failed validation.
    #[error("invalid WFC config field `{field}`: {reason}")]
    InvalidConfig {
        /// Name of the offending field.
        field: String,
        /// Human-readable reason.
        reason: String,
    },
    /// A tile name referenced by adjacency or boundary is not defined in rules.
    #[error("unknown WFC tile `{0}`")]
    UnknownTile(String),
    /// Reserved error for unsolvable configurations if callers opt into errors.
    #[error("WFC failed to solve after {backtracks} backtracks and {iterations} iterations")]
    Unsolved {
        /// Backtracks performed.
        backtracks: u32,
        /// Assignment attempts performed.
        iterations: u32,
    },
}

/// Deterministic 2D Wave Function Collapse solver namespace.
pub struct Wfc2D;

impl Wfc2D {
    /// Generates a deterministic tile grid from `config`.
    ///
    /// Returns `Ok` with [`Wfc2DOutput::solved`] set to `false` (and empty-string
    /// tiles) when no full assignment is found within `max_backtracks`.
    ///
    /// # Errors
    ///
    /// Returns [`WfcError::InvalidConfig`] for malformed dimensions, rules,
    /// weights, or budgets, and [`WfcError::UnknownTile`] for undefined
    /// adjacency or boundary tile names.
    pub fn generate(config: &Wfc2DConfig) -> Result<Wfc2DOutput, WfcError> {
        let sorted = validate_config(config)?;
        let width = config.width as usize;
        let height = config.height as usize;
        let cell_count = width * height;
        let tile_count = sorted.len();
        let all_mask = if tile_count == 64 {
            u64::MAX
        } else {
            (1u64 << tile_count) - 1
        };

        let mut names = Vec::with_capacity(tile_count);
        let mut weights = Vec::with_capacity(tile_count);
        let mut walkable = Vec::with_capacity(tile_count);
        let mut index = BTreeMap::new();
        let mut support = vec![[0u64; 4]; tile_count];

        for (i, rule) in sorted.iter().enumerate() {
            index.insert(rule.name.clone(), i);
            names.push(rule.name.clone());
            weights.push(rule.weight);
            walkable.push(rule.walkable);
        }
        for (i, rule) in sorted.iter().enumerate() {
            let lists = [&rule.north, &rule.east, &rule.south, &rule.west];
            for (dir, list) in lists.into_iter().enumerate() {
                for name in list {
                    let j = index[name];
                    support[i][dir] |= 1u64 << j;
                }
            }
        }

        let mut domains = vec![all_mask; cell_count];
        let mut trail: Vec<(usize, u64)> = Vec::new();
        let mut rng = SplitMix64::new(config.seed);

        let mut iterations: u32 = 0;
        let mut backtracks: u32 = 0;

        // Seed boundary constraints (or every cell) and propagate AC-3 to a fixpoint.
        let mut seeds = Vec::new();
        if let Some(boundary) = &config.boundary {
            let boundary_bit = 1u64 << index[boundary];
            for y in 0..height {
                for x in 0..width {
                    if x == 0 || y == 0 || x + 1 == width || y + 1 == height {
                        let cell = y * width + x;
                        if domains[cell] != boundary_bit {
                            trail.push((cell, domains[cell]));
                            domains[cell] = boundary_bit;
                        }
                        seeds.push(cell);
                    }
                }
            }
        } else {
            seeds.extend(0..cell_count);
        }
        if !propagate(&mut domains, &mut trail, seeds, width, height, &support) {
            return Ok(build_output(
                config, &names, &walkable, None, false, backtracks, iterations,
            ));
        }

        let mut decisions: Vec<Decision> = Vec::new();
        let result_tiles = loop {
            let next = find_min_cell(&domains);
            let Some(cell) = next else {
                let mut tiles = Vec::with_capacity(cell_count);
                for &mask in &domains {
                    let ti = mask.trailing_zeros() as usize;
                    tiles.push(names[ti].clone());
                }
                break Some(tiles);
            };

            let candidates = domains[cell];
            let chosen = pick_weighted(candidates, &weights, &mut rng);
            decisions.push(Decision {
                cell,
                checkpoint: trail.len(),
                remaining_mask: candidates & !chosen,
            });
            iterations = iterations.saturating_add(1);
            if assign(
                &mut domains,
                &mut trail,
                cell,
                chosen,
                width,
                height,
                &support,
            ) {
                continue;
            }

            // Backtrack until an untried alternative succeeds or the budget ends.
            let mut recovered = false;
            while let Some(decision) = decisions.last() {
                if backtracks >= config.max_backtracks {
                    break;
                }
                backtracks += 1;
                let cell = decision.cell;
                let checkpoint = decision.checkpoint;
                let remaining = decision.remaining_mask;
                undo_to(&mut domains, &mut trail, checkpoint);
                if remaining == 0 {
                    decisions.pop();
                    continue;
                }
                let chosen = pick_weighted(remaining, &weights, &mut rng);
                if let Some(top) = decisions.last_mut() {
                    top.remaining_mask &= !chosen;
                }
                iterations = iterations.saturating_add(1);
                if assign(
                    &mut domains,
                    &mut trail,
                    cell,
                    chosen,
                    width,
                    height,
                    &support,
                ) {
                    recovered = true;
                    break;
                }
            }
            if !recovered {
                break None;
            }
        };

        let (solved, tiles_opt) = match result_tiles {
            Some(tiles) => (true, Some(tiles)),
            None => (false, None),
        };
        Ok(build_output(
            config, &names, &walkable, tiles_opt, solved, backtracks, iterations,
        ))
    }
}

struct Decision {
    cell: usize,
    checkpoint: usize,
    remaining_mask: u64,
}

/// Sorted, validated rule list (sorted by tile name).
fn validate_config(config: &Wfc2DConfig) -> Result<Vec<WfcTileRule>, WfcError> {
    if config.width == 0 || config.width > MAX_WFC_DIM {
        return Err(invalid(
            "width",
            format!("must be in 1..={MAX_WFC_DIM}, got {}", config.width),
        ));
    }
    if config.height == 0 || config.height > MAX_WFC_DIM {
        return Err(invalid(
            "height",
            format!("must be in 1..={MAX_WFC_DIM}, got {}", config.height),
        ));
    }
    if config.max_backtracks > MAX_WFC_BACKTRACKS {
        return Err(invalid(
            "max_backtracks",
            format!(
                "must be <= {MAX_WFC_BACKTRACKS}, got {}",
                config.max_backtracks
            ),
        ));
    }
    if config.rules.is_empty() {
        return Err(invalid("rules", "must contain at least one tile rule"));
    }
    if config.rules.len() > MAX_WFC_TILES {
        return Err(invalid(
            "rules",
            format!(
                "at most {MAX_WFC_TILES} tile rules are supported, got {}",
                config.rules.len()
            ),
        ));
    }

    let mut by_name: BTreeMap<&str, &WfcTileRule> = BTreeMap::new();
    for rule in &config.rules {
        if rule.name.is_empty() {
            return Err(invalid("rules", "tile name must not be empty"));
        }
        if by_name.insert(rule.name.as_str(), rule).is_some() {
            return Err(invalid(
                "rules",
                format!("duplicate tile name `{}`", rule.name),
            ));
        }
        if rule.weight == 0 {
            return Err(invalid(
                format!("rules.{}.weight", rule.name),
                "weight must be >= 1",
            ));
        }
    }

    for rule in &config.rules {
        let lists = [
            ("north", &rule.north),
            ("east", &rule.east),
            ("south", &rule.south),
            ("west", &rule.west),
        ];
        for (dir, list) in lists {
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            for name in list {
                if !seen.insert(name.as_str()) {
                    return Err(invalid(
                        format!("rules.{}.{dir}", rule.name),
                        format!("duplicate neighbor `{name}`"),
                    ));
                }
                if !by_name.contains_key(name.as_str()) {
                    return Err(WfcError::UnknownTile(name.clone()));
                }
            }
        }
    }

    if let Some(boundary) = &config.boundary
        && !by_name.contains_key(boundary.as_str())
    {
        return Err(WfcError::UnknownTile(boundary.clone()));
    }

    let sorted: Vec<WfcTileRule> = by_name.into_values().cloned().collect();
    Ok(sorted)
}

fn invalid(field: impl Into<String>, reason: impl Into<String>) -> WfcError {
    WfcError::InvalidConfig {
        field: field.into(),
        reason: reason.into(),
    }
}

/// Deterministic SplitMix64 PRNG.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Selects the lowest unassigned cell with the fewest remaining tiles.
fn find_min_cell(domains: &[u64]) -> Option<usize> {
    let mut best: Option<(usize, u32)> = None;
    for (idx, &mask) in domains.iter().enumerate() {
        let count = mask.count_ones();
        if count > 1 {
            match best {
                Some((_, best_count)) if count >= best_count => {}
                _ => best = Some((idx, count)),
            }
        }
    }
    best.map(|(idx, _)| idx)
}

/// Weighted deterministic draw over the bits set in `mask`.
fn pick_weighted(mask: u64, weights: &[u32], rng: &mut SplitMix64) -> u64 {
    let mut total: u64 = 0;
    let mut m = mask;
    while m != 0 {
        let i = m.trailing_zeros() as usize;
        total += u64::from(weights[i]);
        m &= m - 1;
    }
    let mut roll = rng.next_u64() % total;
    let mut m = mask;
    while m != 0 {
        let i = m.trailing_zeros() as usize;
        let w = u64::from(weights[i]);
        if roll < w {
            return 1u64 << i;
        }
        roll -= w;
        m &= m - 1;
    }
    1u64 << mask.trailing_zeros()
}

/// Assigns a single-tile domain to `cell` and propagates constraints.
fn assign(
    domains: &mut [u64],
    trail: &mut Vec<(usize, u64)>,
    cell: usize,
    mask: u64,
    width: usize,
    height: usize,
    support: &[[u64; 4]],
) -> bool {
    let old = domains[cell];
    if old != mask {
        trail.push((cell, old));
        domains[cell] = mask;
    }
    propagate_worklist(domains, trail, vec![cell], width, height, support)
}

fn propagate(
    domains: &mut [u64],
    trail: &mut Vec<(usize, u64)>,
    seeds: Vec<usize>,
    width: usize,
    height: usize,
    support: &[[u64; 4]],
) -> bool {
    propagate_worklist(domains, trail, seeds, width, height, support)
}

/// AC-3 style propagation over a worklist of changed cells.
fn propagate_worklist(
    domains: &mut [u64],
    trail: &mut Vec<(usize, u64)>,
    seeds: Vec<usize>,
    width: usize,
    height: usize,
    support: &[[u64; 4]],
) -> bool {
    const DX: [isize; 4] = [0, 1, 0, -1];
    const DY: [isize; 4] = [-1, 0, 1, 0];

    let mut queue: VecDeque<usize> = seeds.into_iter().collect();
    while let Some(cell) = queue.pop_front() {
        let domain = domains[cell];
        if domain == 0 {
            return false;
        }
        let x = cell % width;
        let y = cell / width;
        for dir in 0..4 {
            let nx = x as isize + DX[dir];
            let ny = y as isize + DY[dir];
            if nx < 0 || ny < 0 || nx >= width as isize || ny >= height as isize {
                continue;
            }
            let neighbor = ny as usize * width + nx as usize;
            let mut allowed = 0u64;
            let mut m = domain;
            while m != 0 {
                let i = m.trailing_zeros() as usize;
                allowed |= support[i][dir];
                m &= m - 1;
            }
            let old = domains[neighbor];
            let new = old & allowed;
            if new != old {
                trail.push((neighbor, old));
                domains[neighbor] = new;
                if new == 0 {
                    return false;
                }
                queue.push_back(neighbor);
            }
        }
    }
    true
}

fn undo_to(domains: &mut [u64], trail: &mut Vec<(usize, u64)>, checkpoint: usize) {
    while trail.len() > checkpoint {
        if let Some((cell, old)) = trail.pop() {
            domains[cell] = old;
        }
    }
}

fn build_output(
    config: &Wfc2DConfig,
    names: &[String],
    walkable: &[bool],
    tiles: Option<Vec<String>>,
    solved: bool,
    backtracks: u32,
    iterations: u32,
) -> Wfc2DOutput {
    let cell_count = config.width as usize * config.height as usize;
    let (solved, tiles, walkable_count) = match tiles {
        Some(tiles) if solved => {
            let count = tiles
                .iter()
                .filter(|tile| {
                    names
                        .binary_search(tile)
                        .ok()
                        .is_some_and(|idx| walkable[idx])
                })
                .count() as u32;
            (true, tiles, count)
        }
        _ => (false, vec![String::new(); cell_count], 0),
    };
    let mut hasher = blake3::Hasher::new();
    hasher.update(WFC_HASH_DOMAIN);
    hasher.update(&config.width.to_le_bytes());
    hasher.update(&config.height.to_le_bytes());
    hasher.update(&config.seed.to_le_bytes());
    for tile in &tiles {
        hasher.update(&(tile.len() as u32).to_le_bytes());
        hasher.update(tile.as_bytes());
    }
    let hash = hasher.finalize().to_hex().to_string();
    Wfc2DOutput {
        width: config.width,
        height: config.height,
        seed: config.seed,
        tiles,
        solved,
        backtracks,
        iterations,
        walkable_count,
        hash,
    }
}
