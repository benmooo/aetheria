use std::collections::BTreeMap;

use aetheria_ecs::{DiffMode, EntityId, ModifiedEntry, WorldDiff};
use aetheria_math::{StateHash, StateHasher, Tick};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, InputFrame, PresentationCue, ReplayInputEntry, RewindReport,
    RunReport, RunRequest, SimError, SimRunner, StepReport,
};
use serde_json::json;

use super::types::NET_FUZZ_INPUT_DOMAIN;

/// Generates a deterministic, varied [`InputFrame`] for `(seed, tick, player_id)` using `BLAKE3`.
#[must_use]
pub fn seeded_input_frame(seed: u64, tick: u64, player_id: u8) -> InputFrame {
    let mut hasher = blake3::Hasher::new();
    hasher.update(NET_FUZZ_INPUT_DOMAIN);
    hasher.update(&seed.to_le_bytes());
    hasher.update(&tick.to_le_bytes());
    hasher.update(&[player_id]);
    let digest = hasher.finalize();
    let b = digest.as_bytes();

    // Hold movement directions across short bursts so predictions are both meaningful and
    // periodically wrong — exercising rollback replays rather than pure static noise.
    let burst_tick = tick / 6;
    let mut burst_hasher = blake3::Hasher::new();
    burst_hasher.update(NET_FUZZ_INPUT_DOMAIN);
    burst_hasher.update(&seed.to_le_bytes());
    burst_hasher.update(&burst_tick.to_le_bytes());
    burst_hasher.update(&[player_id, 0xA5]);
    let bb = burst_hasher.finalize();
    let burst = bb.as_bytes();

    let move_x = match burst[0] % 3 {
        0 => -1,
        1 => 0,
        _ => 1,
    };
    let move_y = match burst[1] % 3 {
        0 => -1,
        1 => 0,
        _ => 1,
    };

    let aim_x = i16::from_le_bytes([burst[2], burst[3]]).clamp(-32767, 32767);
    let aim_y = i16::from_le_bytes([burst[4], burst[5]]).clamp(-32767, 32767);

    let mut buttons = 0_u16;
    if b[0] < 48 {
        buttons |= BUTTON_PRIMARY;
    }
    if b[1] < 24 {
        buttons |= BUTTON_DASH;
    }

    InputFrame::new(player_id, move_x, move_y, aim_x, aim_y, buttons).clamped()
}

/// Generates a full sorted sparse input schedule covering `0..=max_tick` for all peers.
#[must_use]
pub fn generate_input_schedule(seed: u64, num_players: u8, max_tick: u64) -> Vec<ReplayInputEntry> {
    let mut entries = Vec::new();
    for tick in 0..=max_tick {
        for pid in 0..num_players {
            let frame = seeded_input_frame(seed, tick, pid);
            let entry = ReplayInputEntry::from_frame(Tick::new(tick), frame);
            if !is_neutral_entry(&entry) {
                entries.push(entry);
            }
        }
    }
    entries
}

#[inline]
pub(super) const fn is_neutral_entry(entry: &ReplayInputEntry) -> bool {
    entry.move_x == 0
        && entry.move_y == 0
        && entry.aim_x == 0
        && entry.aim_y == 0
        && entry.buttons == 0
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FuzzSnapshot {
    tick: Tick,
    positions: Vec<(i32, i32)>,
    velocities: Vec<(i32, i32)>,
    hp: Vec<i32>,
    cooldowns: Vec<u16>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    hit_counts: Vec<u32>,
    fault_bit: u64,
    hash: StateHash,
}

/// Fast, 100% deterministic multi-player integer [`SimRunner`] designed for
/// high-throughput rollback fuzzing with real cross-player collision & combat coupling.
#[derive(Clone, Debug)]
pub struct FuzzSim {
    num_players: usize,
    tick: Tick,
    positions: Vec<(i32, i32)>,
    velocities: Vec<(i32, i32)>,
    hp: Vec<i32>,
    cooldowns: Vec<u16>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    hit_counts: Vec<u32>,
    fault_bit: u64,
    inject_desync: Option<(u64, u8)>,
    snapshots: BTreeMap<Tick, FuzzSnapshot>,
    max_retained: usize,
}

impl FuzzSim {
    /// Creates a new deterministic [`FuzzSim`] for `num_players` with bounded checkpoint retention.
    #[must_use]
    pub fn new(num_players: usize, max_retained: usize) -> Self {
        let mut positions = Vec::with_capacity(num_players);
        for i in 0..num_players {
            positions.push(((i as i32) * 32, 0));
        }
        let mut sim = Self {
            num_players,
            tick: Tick::ZERO,
            positions,
            velocities: vec![(0, 0); num_players],
            hp: vec![100; num_players],
            cooldowns: vec![0; num_players],
            dash_counts: vec![0; num_players],
            fire_counts: vec![0; num_players],
            hit_counts: vec![0; num_players],
            fault_bit: 0,
            inject_desync: None,
            snapshots: BTreeMap::new(),
            max_retained: max_retained.max(16),
        };
        let snap = sim.capture();
        sim.snapshots.insert(Tick::ZERO, snap);
        sim
    }

    /// Configures a deterministic 1-bit state flip at post-step tick `at_tick`.
    #[must_use]
    pub const fn with_desync_bit_at(mut self, at_tick: u64, bit_index: u8) -> Self {
        self.inject_desync = Some((at_tick, bit_index & 63));
        self
    }

    fn compute_hash(&self) -> StateHash {
        let mut h = StateHasher::new();
        h.update_bytes(b"aetheria:net_fuzz:sim:v1");
        h.update_u64(self.tick.as_u64());
        h.update_u64(self.fault_bit);
        for i in 0..self.num_players {
            h.update_i64(i64::from(self.positions[i].0));
            h.update_i64(i64::from(self.positions[i].1));
            h.update_i64(i64::from(self.velocities[i].0));
            h.update_i64(i64::from(self.velocities[i].1));
            h.update_i64(i64::from(self.hp[i]));
            h.update_u32(u32::from(self.cooldowns[i]));
            h.update_u32(self.dash_counts[i]);
            h.update_u32(self.fire_counts[i]);
            h.update_u32(self.hit_counts[i]);
        }
        h.finalize()
    }

    fn capture(&self) -> FuzzSnapshot {
        FuzzSnapshot {
            tick: self.tick,
            positions: self.positions.clone(),
            velocities: self.velocities.clone(),
            hp: self.hp.clone(),
            cooldowns: self.cooldowns.clone(),
            dash_counts: self.dash_counts.clone(),
            fire_counts: self.fire_counts.clone(),
            hit_counts: self.hit_counts.clone(),
            fault_bit: self.fault_bit,
            hash: self.compute_hash(),
        }
    }

    fn restore(&mut self, snap: &FuzzSnapshot) {
        self.tick = snap.tick;
        self.positions.clone_from(&snap.positions);
        self.velocities.clone_from(&snap.velocities);
        self.hp.clone_from(&snap.hp);
        self.cooldowns.clone_from(&snap.cooldowns);
        self.dash_counts.clone_from(&snap.dash_counts);
        self.fire_counts.clone_from(&snap.fire_counts);
        self.hit_counts.clone_from(&snap.hit_counts);
        self.fault_bit = snap.fault_bit;
    }

    fn push_snapshot(&mut self, snap: FuzzSnapshot) {
        self.snapshots.insert(snap.tick, snap);
        while self.snapshots.len() > self.max_retained {
            if let Some(&oldest) = self.snapshots.keys().next() {
                self.snapshots.remove(&oldest);
            }
        }
    }
}

impl SimRunner for FuzzSim {
    fn tick(&self) -> Tick {
        self.tick
    }

    fn state_hash(&self) -> Result<StateHash, SimError> {
        Ok(self.compute_hash())
    }

    fn step(&mut self, inputs: &[InputFrame]) -> StepReport {
        let step_tick = self.tick;
        let mut presentation_cues = Vec::new();
        let mut sorted: Vec<InputFrame> = inputs.iter().copied().map(InputFrame::clamped).collect();
        sorted.sort_by_key(|f| f.player_id);

        for f in &sorted {
            let idx = usize::from(f.player_id);
            if idx >= self.num_players {
                continue;
            }
            self.cooldowns[idx] = self.cooldowns[idx].saturating_sub(1);
            let accel = if f.is_dash() { 6 } else { 2 };
            let vx = (self.velocities[idx].0 / 2).saturating_add(i32::from(f.move_x) * accel);
            let vy = (self.velocities[idx].1 / 2).saturating_add(i32::from(f.move_y) * accel);
            self.velocities[idx] = (vx.clamp(-24, 24), vy.clamp(-24, 24));
            self.positions[idx].0 = self.positions[idx]
                .0
                .saturating_add(self.velocities[idx].0)
                .clamp(-1024, 1024);
            self.positions[idx].1 = self.positions[idx]
                .1
                .saturating_add(self.velocities[idx].1)
                .clamp(-1024, 1024);

            if f.is_dash() {
                self.dash_counts[idx] = self.dash_counts[idx].wrapping_add(1);
                presentation_cues.push(PresentationCue::new(
                    step_tick,
                    "camera_shake",
                    Some(EntityId::new(idx as u32, 0)),
                    self.positions[idx].0 as f32,
                    self.positions[idx].1 as f32,
                    1.0,
                ));
            }
            if f.is_primary() && self.cooldowns[idx] == 0 {
                self.cooldowns[idx] = 6;
                self.fire_counts[idx] = self.fire_counts[idx].wrapping_add(1);
                presentation_cues.push(PresentationCue::new(
                    step_tick,
                    "sfx_pulse_fire",
                    Some(EntityId::new(idx as u32, 0)),
                    self.positions[idx].0 as f32,
                    self.positions[idx].1 as f32,
                    0.85,
                ));
                // Cross-player combat coupling so remote mispredictions affect local hashes.
                for other in 0..self.num_players {
                    if other == idx {
                        continue;
                    }
                    let dx = (self.positions[idx].0 - self.positions[other].0).abs();
                    let dy = (self.positions[idx].1 - self.positions[other].1).abs();
                    if dx.saturating_add(dy) <= 48 {
                        self.hit_counts[idx] = self.hit_counts[idx].wrapping_add(1);
                        let next_hp = self.hp[other] - 10;
                        self.hp[other] = if next_hp <= 0 { 100 } else { next_hp };
                        presentation_cues.push(PresentationCue::new(
                            step_tick,
                            "hit_confirm",
                            Some(EntityId::new(other as u32, 0)),
                            self.positions[other].0 as f32,
                            self.positions[other].1 as f32,
                            1.0,
                        ));
                    }
                }
            }
        }

        // Symmetric pairwise separation to couple peer positions deterministically.
        for i in 0..self.num_players {
            for j in (i + 1)..self.num_players {
                let dx = self.positions[j].0 - self.positions[i].0;
                let dy = self.positions[j].1 - self.positions[i].1;
                if dx.abs() < 8 && dy.abs() < 8 {
                    let push = if dx >= 0 { 1 } else { -1 };
                    self.positions[i].0 = self.positions[i].0.saturating_sub(push);
                    self.positions[j].0 = self.positions[j].0.saturating_add(push);
                }
            }
        }

        self.tick = step_tick.next();
        if let Some((at_tick, bit_index)) = self.inject_desync
            && self.tick.as_u64() == at_tick
        {
            self.fault_bit ^= 1_u64 << bit_index;
        }

        let snap = self.capture();
        let hash = snap.hash;
        self.push_snapshot(snap);

        StepReport {
            tick: self.tick,
            hash,
            events: Vec::new(),
            presentation_cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn run(&mut self, req: &RunRequest) -> RunReport {
        let start_tick = self.tick;
        let mut tick_hashes = Vec::new();
        let mut presentation_cues = Vec::new();
        for _ in 0..req.ticks {
            let frames = req.inputs.frames_at(self.tick);
            let r = self.step(&frames);
            tick_hashes.push((r.tick, r.hash));
            presentation_cues.extend(r.presentation_cues);
        }
        RunReport {
            start_tick,
            end_tick: self.tick,
            final_hash: self.compute_hash(),
            tick_hashes,
            events: Vec::new(),
            presentation_cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn rewind(&mut self, target_tick: Tick) -> Result<RewindReport, SimError> {
        if target_tick > self.tick {
            return Err(SimError::CannotRewindForward {
                current: self.tick,
                target: target_tick,
            });
        }
        let Some(snap) = self.snapshots.get(&target_tick).cloned() else {
            return Err(SimError::CheckpointEvicted {
                target: target_tick,
                oldest: self.snapshots.keys().next().copied(),
            });
        };
        self.restore(&snap);
        self.snapshots.retain(|&t, _| t <= target_tick);
        Ok(RewindReport {
            tick: target_tick,
            hash: snap.hash,
            restored_from_checkpoint: target_tick,
            replayed_ticks: 0,
        })
    }

    fn diff(
        &self,
        tick_a: Tick,
        tick_b: Tick,
        _mode: DiffMode,
        _max_entries: usize,
    ) -> Result<WorldDiff, SimError> {
        let snap_a = self
            .snapshots
            .get(&tick_a)
            .ok_or(SimError::CheckpointNotFound(tick_a))?;
        let snap_b = self
            .snapshots
            .get(&tick_b)
            .ok_or(SimError::CheckpointNotFound(tick_b))?;
        let mut modified = Vec::new();
        if snap_a.fault_bit != snap_b.fault_bit {
            modified.push(ModifiedEntry {
                entity_id: EntityId::new(0, 0),
                component: "net_fuzz.state".to_string(),
                path: "fault_bit".to_string(),
                from: json!(snap_a.fault_bit),
                to: json!(snap_b.fault_bit),
            });
        }
        for i in 0..self.num_players.min(snap_a.positions.len()) {
            if snap_a.positions[i] != snap_b.positions[i] {
                modified.push(ModifiedEntry {
                    entity_id: EntityId::new(i as u32, 0),
                    component: "net_fuzz.player".to_string(),
                    path: "position".to_string(),
                    from: json!(snap_a.positions[i]),
                    to: json!(snap_b.positions[i]),
                });
            }
        }
        Ok(WorldDiff {
            spawned: Vec::new(),
            despawned: Vec::new(),
            modified,
            omitted_count: 0,
            hash_a: snap_a.hash,
            hash_b: snap_b.hash,
        })
    }
}
