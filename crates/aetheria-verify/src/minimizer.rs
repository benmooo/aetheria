//! Staged `ddmin` counterexample minimizer and crash clustering (`ADR-0006` §5).

use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InputFrame, InputScript, TickPhase};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Domain prefix for deterministic crash cluster keys.
pub const CRASH_CLUSTER_DOMAIN: &[u8] = b"aetheria:crash:v1:";

/// Default replay budget for [`minimize_input_script`].
pub const DEFAULT_MAX_MINIMIZE_ATTEMPTS: usize = 256;

/// Exact failure signature preserved during minimization and crash clustering.
#[derive(
    Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct FailureSignature {
    /// Violated invariant rule ID.
    pub rule_id: String,
    /// Sorted unique prefab identifiers involved in the failure.
    pub sorted_prefabs: Vec<String>,
    /// Canonical tick phase where the violation occurred.
    pub tick_phase: TickPhase,
}

impl FailureSignature {
    /// Creates a canonicalized [`FailureSignature`] with sorted, deduplicated prefabs.
    #[must_use]
    pub fn new(
        rule_id: impl Into<String>,
        mut prefabs: Vec<String>,
        tick_phase: TickPhase,
    ) -> Self {
        prefabs.sort_unstable();
        prefabs.dedup();
        Self {
            rule_id: rule_id.into(),
            sorted_prefabs: prefabs,
            tick_phase,
        }
    }

    /// Computes the deterministic `BLAKE3` deduplication cluster key.
    #[must_use]
    pub fn cluster_key(&self) -> StateHash {
        let mut hasher = blake3::Hasher::new();
        hasher.update(CRASH_CLUSTER_DOMAIN);
        hasher.update(&(self.rule_id.len() as u32).to_le_bytes());
        hasher.update(self.rule_id.as_bytes());
        hasher.update(&(self.sorted_prefabs.len() as u32).to_le_bytes());
        for prefab in &self.sorted_prefabs {
            hasher.update(&(prefab.len() as u32).to_le_bytes());
            hasher.update(prefab.as_bytes());
        }
        let phase_id: u8 = match self.tick_phase {
            TickPhase::InputIngest => 0,
            TickPhase::ScriptPreStep => 1,
            TickPhase::GameplayIntent => 2,
            TickPhase::PhysicsStep => 3,
            TickPhase::CombatAndState => 4,
            TickPhase::InvariantCheck => 5,
            TickPhase::HashAndCheckpoint => 6,
        };
        hasher.update(&[phase_id]);
        StateHash::from_bytes(*hasher.finalize().as_bytes())
    }
}

/// Recorded reproducible failure eligible for clustering and minimization.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedFailure {
    /// Exact failure signature.
    pub signature: FailureSignature,
    /// Seed that triggered this failure.
    pub seed: u64,
    /// Earliest tick where the failure occurred.
    pub first_violation_tick: Tick,
    /// Input script reproducing the failure.
    pub input_script: InputScript,
}

/// Deduplicated group of failures sharing the same [`FailureSignature::cluster_key`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CrashCluster {
    /// Deterministic `BLAKE3` cluster identifier.
    pub cluster_key: StateHash,
    /// Shared failure signature.
    pub signature: FailureSignature,
    /// Total number of recorded occurrences in this cluster.
    pub count: usize,
    /// Sorted unique seeds reproducing this failure.
    pub affected_seeds: Vec<u64>,
    /// Shortest reproducing [`InputScript`] seen in the cluster.
    pub shortest_script: InputScript,
    /// Entry count of `shortest_script`.
    pub shortest_len: usize,
}

/// Groups and deduplicates failures deterministically by `cluster_key`.
#[must_use]
pub fn cluster_failures(failures: &[RecordedFailure]) -> Vec<CrashCluster> {
    struct Acc {
        signature: FailureSignature,
        count: usize,
        seeds: BTreeSet<u64>,
        shortest_script: InputScript,
        shortest_len: usize,
        shortest_seed: u64,
    }

    let mut groups: BTreeMap<StateHash, Acc> = BTreeMap::new();
    for f in failures {
        let key = f.signature.cluster_key();
        let entry_len = f.input_script.frames.values().map(Vec::len).sum();
        groups
            .entry(key)
            .and_modify(|acc| {
                acc.count += 1;
                acc.seeds.insert(f.seed);
                if (entry_len, f.seed) < (acc.shortest_len, acc.shortest_seed) {
                    acc.shortest_len = entry_len;
                    acc.shortest_seed = f.seed;
                    acc.shortest_script = f.input_script.clone();
                }
            })
            .or_insert_with(|| {
                let mut seeds = BTreeSet::new();
                seeds.insert(f.seed);
                Acc {
                    signature: f.signature.clone(),
                    count: 1,
                    seeds,
                    shortest_script: f.input_script.clone(),
                    shortest_len: entry_len,
                    shortest_seed: f.seed,
                }
            });
    }

    groups
        .into_iter()
        .map(|(cluster_key, acc)| CrashCluster {
            cluster_key,
            signature: acc.signature,
            count: acc.count,
            affected_seeds: acc.seeds.into_iter().collect(),
            shortest_script: acc.shortest_script,
            shortest_len: acc.shortest_len,
        })
        .collect()
}

/// Output summary produced by [`minimize_input_script`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MinimizationReport {
    /// Target signature preserved throughout reduction.
    pub signature: FailureSignature,
    /// Original number of sparse `(tick, InputFrame)` entries.
    pub original_entries: usize,
    /// Final minimized number of sparse entries.
    pub minimized_entries: usize,
    /// Highest tick key in the original script.
    pub original_last_tick: u64,
    /// Highest tick key in the minimized script.
    pub minimized_last_tick: u64,
    /// Total replay evaluations consumed.
    pub attempts: usize,
    /// Whether the returned script still reproduces `signature`.
    pub preserved: bool,
    /// Minimized [`InputScript`].
    pub minimized_script: InputScript,
}

fn flatten_entries(script: &InputScript) -> Vec<(Tick, InputFrame)> {
    let mut out = Vec::new();
    for (&tick, list) in &script.frames {
        for &frame in list {
            out.push((tick, frame));
        }
    }
    out
}

fn rebuild_script(
    hold_mode: aetheria_sim::HoldMode,
    entries: &[(Tick, InputFrame)],
) -> InputScript {
    let mut script = InputScript::with_hold_mode(hold_mode);
    for &(tick, frame) in entries {
        script.set_frame(tick, frame);
    }
    script
}

fn last_tick(script: &InputScript) -> u64 {
    script.frames.keys().next_back().map_or(0, |t| t.as_u64())
}

/// Shrinks `script` via staged `ddmin` reduction while preserving exact `target_sig`:
/// 1. Binary-search tail truncation
/// 2. Coarse chunk removal (`ddmin`)
/// 3. Idle-gap collapse
/// 4. Button bitmask stripping & aim zeroing
pub fn minimize_input_script<F>(
    script: &InputScript,
    target_sig: &FailureSignature,
    mut runner: F,
    max_attempts: usize,
) -> MinimizationReport
where
    F: FnMut(&InputScript) -> Option<FailureSignature>,
{
    let hold_mode = script.hold_mode;
    let original = flatten_entries(script);
    let original_entries = original.len();
    let original_last_tick = last_tick(script);

    let mut attempts = 0usize;
    let mut reproduces = |attempts: &mut usize, candidate: &InputScript| -> bool {
        if *attempts >= max_attempts {
            return false;
        }
        *attempts += 1;
        runner(candidate).as_ref() == Some(target_sig)
    };

    let preserved = reproduces(&mut attempts, script);
    if !preserved {
        return MinimizationReport {
            signature: target_sig.clone(),
            original_entries,
            minimized_entries: original_entries,
            original_last_tick,
            minimized_last_tick: original_last_tick,
            attempts,
            preserved: false,
            minimized_script: script.clone(),
        };
    }

    let mut entries = original;

    // Stage 1: Binary-search tail truncation.
    if !entries.is_empty() && attempts < max_attempts {
        let mut lo = 1usize;
        let mut hi = entries.len();
        while lo < hi && attempts < max_attempts {
            let mid = lo + (hi - lo) / 2;
            let cand = rebuild_script(hold_mode, &entries[..mid]);
            if reproduces(&mut attempts, &cand) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        entries.truncate(hi);
    }

    // Stage 2: Coarse chunk removal (ddmin).
    let mut num_chunks = 2usize;
    while entries.len() > 1 && num_chunks <= entries.len() && attempts < max_attempts {
        let chunk_size = entries.len().div_ceil(num_chunks);
        let mut removed_any = false;
        let mut start = 0usize;
        while start < entries.len() && attempts < max_attempts {
            let end = (start + chunk_size).min(entries.len());
            if end == start {
                break;
            }
            let mut candidate_entries = Vec::with_capacity(entries.len() - (end - start));
            candidate_entries.extend_from_slice(&entries[..start]);
            candidate_entries.extend_from_slice(&entries[end..]);
            let cand = rebuild_script(hold_mode, &candidate_entries);
            if reproduces(&mut attempts, &cand) {
                entries = candidate_entries;
                removed_any = true;
                // Keep `start` at the same index to inspect the next chunk.
            } else {
                start = end;
            }
        }
        if removed_any {
            num_chunks = num_chunks.saturating_sub(1).max(2);
        } else if num_chunks >= entries.len() {
            break;
        } else {
            num_chunks = (num_chunks * 2).min(entries.len());
        }
    }

    // Stage 3: Idle-gap collapse — first shift earliest tick to 0 preserving relative spacing,
    // then try collapsing all gaps to stride 1.
    if !entries.is_empty() && attempts < max_attempts {
        let base_tick = entries[0].0.as_u64();
        if base_tick > 0 {
            let shifted: Vec<(Tick, InputFrame)> = entries
                .iter()
                .map(|&(t, f)| (Tick::new(t.as_u64().saturating_sub(base_tick)), f))
                .collect();
            let cand = rebuild_script(hold_mode, &shifted);
            if reproduces(&mut attempts, &cand) {
                entries = shifted;
            }
        }
    }
    if !entries.is_empty() && attempts < max_attempts {
        let compacted: Vec<(Tick, InputFrame)> = entries
            .iter()
            .enumerate()
            .map(|(i, &(_, f))| (Tick::new(i as u64), f))
            .collect();
        if compacted != entries {
            let cand = rebuild_script(hold_mode, &compacted);
            if reproduces(&mut attempts, &cand) {
                entries = compacted;
            }
        }
    }

    // Stage 4: Button bitmask stripping & aim zeroing.
    for idx in 0..entries.len() {
        if attempts >= max_attempts {
            break;
        }
        let buttons = entries[idx].1.buttons;
        for bit in 0..16_u16 {
            if attempts >= max_attempts {
                break;
            }
            let mask = 1_u16 << bit;
            if (buttons & mask) == 0 {
                continue;
            }
            let mut trial = entries.clone();
            trial[idx].1.buttons &= !mask;
            let cand = rebuild_script(hold_mode, &trial);
            if reproduces(&mut attempts, &cand) {
                entries = trial;
            }
        }
        if (entries[idx].1.aim_x != 0 || entries[idx].1.aim_y != 0) && attempts < max_attempts {
            let mut trial = entries.clone();
            trial[idx].1.aim_x = 0;
            trial[idx].1.aim_y = 0;
            let cand = rebuild_script(hold_mode, &trial);
            if reproduces(&mut attempts, &cand) {
                entries = trial;
            }
        }
    }

    let minimized_script = rebuild_script(hold_mode, &entries);
    let minimized_entries = entries.len();
    let minimized_last_tick = last_tick(&minimized_script);

    MinimizationReport {
        signature: target_sig.clone(),
        original_entries,
        minimized_entries,
        original_last_tick,
        minimized_last_tick,
        attempts,
        preserved: true,
        minimized_script,
    }
}
