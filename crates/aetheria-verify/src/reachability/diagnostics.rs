//! Softlock, self-locking key, and dead-end diagnostic helpers for reachability solvers.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aetheria_spec::CompiledLevel;

use super::platformer::{PlatformerEdge, PlatformerState, StandInfo};
use super::top_down::{RegionEdge, SearchState};
use super::types::{PlatformerReachConfig, SoftlockIssue};

pub(super) fn can_reach_exit_from(
    start: SearchState,
    adj: &[Vec<&RegionEdge>],
    region_keys: &[u64],
    region_switches: &[u64],
    exit_regions: &BTreeSet<usize>,
) -> bool {
    let mut seen: BTreeSet<SearchState> = BTreeSet::new();
    let mut q: VecDeque<SearchState> = VecDeque::new();
    seen.insert(start);
    q.push_back(start);

    while let Some(s) = q.pop_front() {
        if exit_regions.contains(&s.region) {
            return true;
        }
        for edge in &adj[s.region] {
            if let Some(req_k) = edge.required_key_bit
                && (s.keys & req_k) != req_k
            {
                continue;
            }
            if let Some(req_s) = edge.required_switch_bit
                && (s.switches & req_s) != req_s
            {
                continue;
            }
            let next = SearchState {
                region: edge.to,
                keys: s.keys | region_keys[edge.to],
                switches: s.switches | region_switches[edge.to],
            };
            if seen.insert(next) {
                q.push_back(next);
            }
        }
    }
    false
}

pub(super) fn can_platformer_reach_exit(
    start: PlatformerState,
    adj: &[Vec<&PlatformerEdge>],
    stand_keys: &[u64],
    stand_switches: &[u64],
    exit_stands: &BTreeSet<usize>,
) -> bool {
    can_reach_any_stand_with_key(start, adj, stand_keys, stand_switches, exit_stands)
}

pub(super) fn can_reach_any_stand_with_key(
    start: PlatformerState,
    adj: &[Vec<&PlatformerEdge>],
    stand_keys: &[u64],
    stand_switches: &[u64],
    targets: &BTreeSet<usize>,
) -> bool {
    let mut seen: BTreeSet<PlatformerState> = BTreeSet::new();
    let mut q: VecDeque<PlatformerState> = VecDeque::new();
    seen.insert(start);
    q.push_back(start);

    while let Some(s) = q.pop_front() {
        if targets.contains(&s.stand) {
            return true;
        }
        for edge in &adj[s.stand] {
            if (s.keys & edge.required_keys) != edge.required_keys {
                continue;
            }
            if (s.switches & edge.required_switches) != edge.required_switches {
                continue;
            }
            let next = PlatformerState {
                stand: edge.to,
                keys: s.keys | stand_keys[edge.to],
                switches: s.switches | stand_switches[edge.to],
            };
            if seen.insert(next) {
                q.push_back(next);
            }
        }
    }
    false
}

pub(super) struct PlatformerDiagnosticInput<'a> {
    pub(super) level: &'a CompiledLevel,
    pub(super) config: &'a PlatformerReachConfig,
    pub(super) start_state: PlatformerState,
    pub(super) reached_exit: bool,
    pub(super) shard_names: &'a [String],
    pub(super) reached_shards: &'a BTreeSet<usize>,
    pub(super) key_bits: &'a BTreeMap<String, u64>,
    pub(super) collected_keys_union: u64,
    pub(super) key_stands: &'a BTreeMap<String, BTreeSet<usize>>,
    pub(super) entered_via_drop: &'a BTreeSet<PlatformerState>,
    pub(super) exit_stands: &'a BTreeSet<usize>,
    pub(super) stands: &'a [StandInfo],
    pub(super) adj: &'a [Vec<&'a PlatformerEdge>],
    pub(super) stand_keys: &'a [u64],
    pub(super) stand_switches: &'a [u64],
}

pub(super) fn collect_platformer_diagnostics(
    input: &PlatformerDiagnosticInput<'_>,
) -> (Vec<String>, Vec<SoftlockIssue>) {
    let mut unreached_targets = Vec::new();
    let mut softlocks = Vec::new();

    if !input.reached_exit {
        unreached_targets.push(input.level.exit.clone());
        softlocks.push(SoftlockIssue {
            region_id: input.start_state.stand,
            kind: "unreachable_exit".to_string(),
            detail: format!("exit `{}` is not reachable from entry", input.level.exit),
        });
    }

    for (sid, label) in input.shard_names.iter().enumerate() {
        if !input.reached_shards.contains(&sid) {
            unreached_targets.push(label.clone());
            if input.config.require_all_shards {
                softlocks.push(SoftlockIssue {
                    region_id: usize::MAX,
                    kind: "unreachable_target".to_string(),
                    detail: format!("shard/objective `{label}` is unreachable"),
                });
            }
        }
    }

    // Detect self-locking keys: key is never collected normally, yet becomes reachable
    // when starting with that very key bit granted (i.e. locked behind its own door).
    for (key_id, &bit) in input.key_bits {
        if (input.collected_keys_union & bit) != 0 {
            continue;
        }
        if let Some(stands_with_key) = input.key_stands.get(key_id)
            && !stands_with_key.is_empty()
            && can_reach_any_stand_with_key(
                PlatformerState {
                    stand: input.start_state.stand,
                    keys: input.start_state.keys | bit,
                    switches: input.start_state.switches,
                },
                input.adj,
                input.stand_keys,
                input.stand_switches,
                stands_with_key,
            )
        {
            softlocks.push(SoftlockIssue {
                region_id: *stands_with_key.first().unwrap_or(&usize::MAX),
                kind: "self_locking_key".to_string(),
                detail: format!("key `{key_id}` is locked behind its own door"),
            });
        }
    }

    // Detect one-way drop/fall dead-end softlocks.
    let mut reported_dead_end_stands: BTreeSet<usize> = BTreeSet::new();
    for state in input.entered_via_drop {
        if input.exit_stands.contains(&state.stand) {
            continue;
        }
        if !can_platformer_reach_exit(
            *state,
            input.adj,
            input.stand_keys,
            input.stand_switches,
            input.exit_stands,
        ) && reported_dead_end_stands.insert(state.stand)
        {
            softlocks.push(SoftlockIssue {
                region_id: state.stand,
                kind: "dead_end_softlock".to_string(),
                detail: format!(
                    "one-way drop/fall lands at ({}, {}) with no path back to exit",
                    input.stands[state.stand].col, input.stands[state.stand].row
                ),
            });
        }
    }

    (unreached_targets, softlocks)
}
