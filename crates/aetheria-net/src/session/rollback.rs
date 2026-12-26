use aetheria_ecs::DiffMode;
use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InputFrame, ReplayInputEntry, SimRunner};

use crate::error::NetError;
use crate::protocol::{
    ChecksumFrame, InputPacket, MAX_REDUNDANT_FRAMES_PER_PACKET, NetPacket, decode_packet,
    encode_packet,
};
use crate::repro::{NETREPRO_FORMAT_VERSION, NetReproBundle};
use crate::transport::NetTransport;

use super::{RollbackEvent, RollbackSession};

impl<B, T> RollbackSession<B, T>
where
    B: SimRunner,
    T: NetTransport,
{
    pub(super) fn ingest_packets(&mut self) -> Option<Tick> {
        let cur = self.sim.tick();
        let incoming = self.transport.poll_recv();
        let mut earliest_misprediction: Option<Tick> = None;

        for (from_peer, bytes) in incoming {
            if from_peer >= self.config.num_players || from_peer == self.config.local_player_id {
                self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                continue;
            }
            let Ok(packet) = decode_packet(&bytes) else {
                self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                continue;
            };
            self.stats.packets_received = self.stats.packets_received.saturating_add(1);

            match packet {
                NetPacket::Input(pkt) => {
                    if pkt.player_id != from_peer {
                        self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                        continue;
                    }
                    if let Some(ack) = pkt.ack_tick {
                        self.peer_ack_tick
                            .entry(from_peer)
                            .and_modify(|prev| {
                                if ack > *prev {
                                    *prev = ack;
                                }
                            })
                            .or_insert(ack);
                    }
                    for (frame_tick, raw_frame) in pkt.entries() {
                        let mut frame = raw_frame.clamped();
                        frame.player_id = from_peer;
                        let slot = self.confirmed_inputs.entry(frame_tick).or_default();
                        slot.entry(from_peer).or_insert(frame);

                        if frame_tick < cur
                            && let Some(applied) = self
                                .applied_inputs
                                .get(&frame_tick)
                                .and_then(|m| m.get(&from_peer))
                            && *applied != frame
                        {
                            earliest_misprediction = Some(
                                earliest_misprediction.map_or(frame_tick, |e| e.min(frame_tick)),
                            );
                        }
                    }
                    self.advance_contiguous_confirmed(from_peer);
                }
                NetPacket::Checksum(cf) => {
                    if cf.player_id != from_peer {
                        self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                        continue;
                    }
                    self.remote_checksums
                        .entry(cf.tick)
                        .or_default()
                        .insert(from_peer, cf.hash);
                }
                NetPacket::Ack {
                    player_id,
                    contiguous_tick,
                } => {
                    if player_id != from_peer {
                        self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                        continue;
                    }
                    self.peer_ack_tick
                        .entry(from_peer)
                        .and_modify(|prev| {
                            if contiguous_tick > *prev {
                                *prev = contiguous_tick;
                            }
                        })
                        .or_insert(contiguous_tick);
                }
                NetPacket::Ping { seq, sent_ms } => {
                    if let Ok(encoded) = encode_packet(&NetPacket::Pong { seq, sent_ms }) {
                        let _ = self.transport.send(from_peer, &encoded);
                        self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
                    }
                }
                NetPacket::Pong { .. } => {}
            }
        }

        earliest_misprediction
    }

    pub(super) fn advance_contiguous_confirmed(&mut self, player_id: u8) {
        let mut next = self
            .peer_contiguous_confirmed
            .get(&player_id)
            .copied()
            .flatten()
            .map_or(Tick::ZERO, Tick::next);
        while self
            .confirmed_inputs
            .get(&next)
            .is_some_and(|m| m.contains_key(&player_id))
        {
            self.peer_contiguous_confirmed.insert(player_id, Some(next));
            next = next.next();
        }
    }

    pub(super) fn resolve_inputs_for_tick(&self, tick: Tick) -> Vec<InputFrame> {
        let mut out = Vec::with_capacity(self.config.num_players as usize);
        for p in 0..self.config.num_players {
            let frame =
                if let Some(confirmed) = self.confirmed_inputs.get(&tick).and_then(|m| m.get(&p)) {
                    *confirmed
                } else {
                    self.predict_input(p, tick)
                };
            out.push(frame);
        }
        out
    }

    fn predict_input(&self, player_id: u8, tick: Tick) -> InputFrame {
        // Repeat the last confirmed frame strictly before `tick` (ADR-0012 §2.1).
        for (&t, map) in self.confirmed_inputs.range(..tick).rev() {
            let _ = t;
            if let Some(&frame) = map.get(&player_id) {
                return frame;
            }
        }
        InputFrame::neutral(player_id)
    }

    pub(super) fn record_applied_inputs(&mut self, tick: Tick, inputs: &[InputFrame]) {
        let map = self.applied_inputs.entry(tick).or_default();
        map.clear();
        for &f in inputs {
            map.insert(f.player_id, f);
        }
    }

    pub(super) fn rollback_and_replay(
        &mut self,
        target_tick: Tick,
    ) -> Result<RollbackEvent, NetError> {
        let from_tick = self.sim.tick();
        let depth = from_tick.as_u64().saturating_sub(target_tick.as_u64()) as u32;

        self.sim
            .rewind(target_tick)
            .map_err(|source| NetError::Sim {
                tick: target_tick,
                source,
            })?;

        let prev_suppressed = self.cue_buffer.suppressed_count();
        while self.sim.tick() < from_tick {
            let t = self.sim.tick();
            let inputs = self.resolve_inputs_for_tick(t);
            self.record_applied_inputs(t, &inputs);
            let report = self.sim.step(&inputs);
            self.tick_hashes.insert(report.tick, report.hash);
            self.cue_buffer.record_batch(report.presentation_cues);
        }
        let suppressed_delta = self.cue_buffer.suppressed_count() - prev_suppressed;

        self.stats.rollbacks_executed = self.stats.rollbacks_executed.saturating_add(1);
        self.stats.ticks_replayed = self.stats.ticks_replayed.saturating_add(u64::from(depth));
        self.stats.cues_suppressed = self.stats.cues_suppressed.saturating_add(suppressed_delta);
        if depth > self.stats.max_rollback_depth {
            self.stats.max_rollback_depth = depth;
        }
        if depth > self.config.max_rollback_ticks {
            self.stats.over_budget_rollbacks = self.stats.over_budget_rollbacks.saturating_add(1);
        }

        Ok(RollbackEvent::RollbackExecuted {
            from_tick: from_tick.as_u64(),
            to_tick: target_tick.as_u64(),
            depth,
        })
    }

    pub(super) fn send_local_inputs(&mut self) -> Result<(), NetError> {
        let Some(latest) = self.last_local_input_tick else {
            return Ok(());
        };
        let redundancy = u64::from(self.config.input_redundancy_frames);
        let max_span = MAX_REDUNDANT_FRAMES_PER_PACKET as u64;
        let local_id = self.config.local_player_id;

        for peer_id in 0..self.config.num_players {
            if peer_id == local_id {
                continue;
            }
            let redundant_start = latest.as_u64().saturating_sub(redundancy.saturating_sub(1));
            let ack_start = self
                .peer_ack_tick
                .get(&peer_id)
                .map_or(0, |t| t.as_u64().saturating_add(1));
            let floor = latest.as_u64().saturating_sub(max_span.saturating_sub(1));
            let start = redundant_start.min(ack_start).max(floor);

            let mut frames = Vec::with_capacity((latest.as_u64() - start + 1) as usize);
            let mut actual_start = None;
            for tick_val in start..=latest.as_u64() {
                let t = Tick::new(tick_val);
                if let Some(&frame) = self.confirmed_inputs.get(&t).and_then(|m| m.get(&local_id)) {
                    if actual_start.is_none() {
                        actual_start = Some(t);
                    }
                    frames.push(frame);
                } else if actual_start.is_some() {
                    break;
                }
            }

            if let Some(start_tick) = actual_start {
                let pkt = NetPacket::Input(InputPacket {
                    player_id: local_id,
                    start_tick,
                    ack_tick: self
                        .peer_contiguous_confirmed
                        .get(&peer_id)
                        .copied()
                        .flatten(),
                    frames,
                });
                let bytes = encode_packet(&pkt)?;
                self.transport.send(peer_id, &bytes)?;
                self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
            }
        }
        Ok(())
    }

    pub(super) fn update_stall_states(&mut self, events: &mut Vec<RollbackEvent>) {
        let cur = self.sim.tick().as_u64();
        let local_id = self.config.local_player_id;
        let max_stall = u64::from(self.config.max_prediction_stall_ticks);

        for peer_id in 0..self.config.num_players {
            if peer_id == local_id {
                continue;
            }
            let confirmed_frontier = self
                .peer_contiguous_confirmed
                .get(&peer_id)
                .copied()
                .flatten()
                .map_or(0, |t| t.as_u64().saturating_add(1));
            let missing = cur.saturating_sub(confirmed_frontier);

            if missing > max_stall {
                if self.stalled_peers.insert(peer_id) {
                    events.push(RollbackEvent::PeerStalled {
                        player_id: peer_id,
                        missing_ticks: missing as u32,
                    });
                }
            } else if self.stalled_peers.remove(&peer_id) {
                events.push(RollbackEvent::PeerReconnected { player_id: peer_id });
            }
        }
    }

    pub(super) fn process_checksums(
        &mut self,
        events: &mut Vec<RollbackEvent>,
    ) -> Result<(), NetError> {
        let confirmed_state = self.confirmed_state_tick();
        let interval = u64::from(self.config.sync_check_interval_ticks);
        let local_id = self.config.local_player_id;

        // Broadcast local checksums for newly confirmed sync check ticks.
        while self.next_sync_tick <= confirmed_state {
            let sync_tick = self.next_sync_tick;
            self.next_sync_tick = self.next_sync_tick.saturating_add(interval);

            if let Some(&hash) = self.tick_hashes.get(&sync_tick) {
                self.local_checksums.insert(sync_tick, hash);
                let frame = ChecksumFrame {
                    player_id: local_id,
                    tick: sync_tick,
                    hash,
                };
                let bytes = encode_packet(&NetPacket::Checksum(frame))?;
                for peer_id in 0..self.config.num_players {
                    if peer_id == local_id {
                        continue;
                    }
                    self.transport.send(peer_id, &bytes)?;
                    self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
                }
                self.stats.checksums_sent = self.stats.checksums_sent.saturating_add(1);
            }
        }

        // Compare local vs received remote checksums for each sync tick.
        let local_entries: Vec<(Tick, StateHash)> =
            self.local_checksums.iter().map(|(&t, &h)| (t, h)).collect();
        for (sync_tick, local_hash) in local_entries {
            let Some(remotes) = self.remote_checksums.get(&sync_tick) else {
                continue;
            };
            let remote_list: Vec<(u8, StateHash)> = remotes.iter().map(|(&p, &h)| (p, h)).collect();
            for (remote_id, remote_hash) in remote_list {
                if self
                    .verified_checksum_pairs
                    .contains(&(sync_tick, remote_id))
                {
                    continue;
                }
                if local_hash == remote_hash {
                    self.verified_checksum_pairs.insert((sync_tick, remote_id));
                } else if self.emitted_desync_pairs.insert((sync_tick, remote_id)) {
                    let repro_bundle = self.build_repro_bundle(sync_tick, local_hash, remote_hash);
                    self.last_desync_diff = self
                        .last_ok_checksum_tick
                        .and_then(|ok_t| self.sim.diff(ok_t, sync_tick, DiffMode::Strict, 32).ok());
                    self.stats.desyncs_detected = self.stats.desyncs_detected.saturating_add(1);
                    events.push(RollbackEvent::DesyncDetected {
                        tick: sync_tick.as_u64(),
                        local_hash,
                        remote_hash,
                        repro_bundle,
                    });
                }
            }

            let expected_remotes = usize::from(self.config.num_players - 1);
            let ok_count = (0..self.config.num_players)
                .filter(|&p| p != local_id)
                .filter(|&p| self.verified_checksum_pairs.contains(&(sync_tick, p)))
                .count();
            if ok_count == expected_remotes && self.emitted_ok_ticks.insert(sync_tick) {
                self.last_ok_checksum_tick = Some(
                    self.last_ok_checksum_tick
                        .map_or(sync_tick, |prev| prev.max(sync_tick)),
                );
                self.stats.checksums_ok = self.stats.checksums_ok.saturating_add(1);
                events.push(RollbackEvent::ChecksumOk {
                    tick: sync_tick.as_u64(),
                    hash: local_hash,
                });
            }
        }

        Ok(())
    }

    fn build_repro_bundle(
        &self,
        mismatch_tick: Tick,
        local_hash: StateHash,
        remote_hash: StateHash,
    ) -> NetReproBundle {
        let mut inputs = Vec::new();
        for (&tick, map) in self.confirmed_inputs.range(..=mismatch_tick) {
            for (&player_id, &frame) in map {
                let mut f = frame;
                f.player_id = player_id;
                inputs.push(ReplayInputEntry::from_frame(tick, f));
            }
        }
        NetReproBundle {
            format_version: NETREPRO_FORMAT_VERSION,
            seed: self.seed,
            spec_hash: self.spec_hash.clone(),
            num_players: self.config.num_players,
            rollback_config: self.config.to_repro_config(),
            fault_profile: self.fault_profile,
            mismatch_tick: mismatch_tick.as_u64(),
            inputs,
            local_hash: local_hash.to_hex(),
            remote_hash: remote_hash.to_hex(),
        }
    }

    pub(super) fn prune_history(&mut self) {
        let confirmed_state = self.confirmed_state_tick();
        let retention = u64::from(self.config.sync_check_interval_ticks)
            .max(u64::from(self.config.max_prediction_stall_ticks))
            .max(MAX_REDUNDANT_FRAMES_PER_PACKET as u64)
            .saturating_mul(2);

        let min_keep = confirmed_state.as_u64().saturating_sub(retention);
        let min_keep_tick = Tick::new(min_keep);

        // Keep applied_inputs only for potentially unconfirmed ticks.
        self.applied_inputs
            .retain(|&t, _| t >= confirmed_state.saturating_sub(1));
        self.confirmed_inputs.retain(|&t, _| t >= min_keep_tick);
        self.tick_hashes.retain(|&t, _| t >= min_keep_tick);
        self.cue_buffer.prune_before(
            confirmed_state.saturating_sub(u64::from(self.config.max_rollback_ticks)),
        );

        // Retain checksum maps only for ticks that haven't been cleared past retention.
        self.local_checksums.retain(|&t, _| t >= min_keep_tick);
        self.remote_checksums.retain(|&t, _| t >= min_keep_tick);
        self.verified_checksum_pairs
            .retain(|&(t, _)| t >= min_keep_tick);
        self.emitted_ok_ticks.retain(|&t| t >= min_keep_tick);
        self.emitted_desync_pairs
            .retain(|&(t, _)| t >= min_keep_tick);
    }
}
