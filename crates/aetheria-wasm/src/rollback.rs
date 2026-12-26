//! WebRTC rollback session bridge exports and in-memory transport queue.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use aetheria_blueprint::build_blueprint_sim;
use aetheria_math::Tick;
use aetheria_net::{NetError, NetTransport, RollbackConfig, RollbackEvent, RollbackSession};
use aetheria_sim::{InputFrame, SimWorld};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::memory::{read_bytes_slice, read_utf8_slice, with_state};
use crate::{
    DEFAULT_LEVEL_ID, DEFAULT_MAX_PACKET_BYTES, DEFAULT_MAX_RECV_QUEUE, DEFAULT_MAX_SEND_QUEUE,
};

#[derive(Default)]
struct QueueTransportState {
    recv_queue: VecDeque<(u8, Vec<u8>)>,
    send_queue: VecDeque<(u8, Vec<u8>)>,
    rtt_ms: BTreeMap<u8, u32>,
    dropped_recv_overflow: u64,
    dropped_send_overflow: u64,
}

/// Minimal in-memory [`NetTransport`] bridge between `aetheria_net::RollbackSession`
/// and the browser `WebRtcTransport` (`viewer/src/engine/webrtcTransport.ts`).
#[derive(Clone, Default)]
pub(crate) struct QueueTransport {
    num_players: u8,
    inner: Arc<Mutex<QueueTransportState>>,
}

impl QueueTransport {
    fn new(num_players: u8) -> Self {
        Self {
            num_players,
            inner: Arc::new(Mutex::new(QueueTransportState::default())),
        }
    }

    fn push_recv(&self, from_peer: u8, packet: Vec<u8>) -> Result<usize, NetError> {
        if from_peer >= self.num_players {
            return Err(NetError::InvalidPeer {
                peer_id: from_peer,
                num_players: self.num_players,
            });
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| NetError::Transport("QueueTransport mutex poisoned".to_string()))?;
        if guard.recv_queue.len() >= DEFAULT_MAX_RECV_QUEUE {
            guard.recv_queue.pop_front();
            guard.dropped_recv_overflow = guard.dropped_recv_overflow.saturating_add(1);
        }
        guard.recv_queue.push_back((from_peer, packet));
        Ok(guard.recv_queue.len())
    }

    fn drain_send(&self) -> (Vec<(u8, Vec<u8>)>, u64) {
        self.inner.lock().map_or_else(
            |_| (Vec::new(), 0),
            |mut guard| {
                let packets = guard.send_queue.drain(..).collect();
                (packets, guard.dropped_send_overflow)
            },
        )
    }

    fn outbound_len(&self) -> usize {
        self.inner.lock().map_or(0, |guard| guard.send_queue.len())
    }
}

impl NetTransport for QueueTransport {
    fn send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError> {
        if peer_id >= self.num_players {
            return Err(NetError::InvalidPeer {
                peer_id,
                num_players: self.num_players,
            });
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| NetError::Transport("QueueTransport mutex poisoned".to_string()))?;
        if guard.send_queue.len() >= DEFAULT_MAX_SEND_QUEUE {
            guard.send_queue.pop_front();
            guard.dropped_send_overflow = guard.dropped_send_overflow.saturating_add(1);
        }
        guard.send_queue.push_back((peer_id, packet.to_vec()));
        Ok(())
    }

    fn poll_recv(&mut self) -> Vec<(u8, Vec<u8>)> {
        self.inner.lock().map_or_else(
            |_| Vec::new(),
            |mut guard| guard.recv_queue.drain(..).collect(),
        )
    }

    fn estimated_rtt_ms(&self, peer_id: u8) -> u32 {
        self.inner
            .lock()
            .map_or(0, |guard| guard.rtt_ms.get(&peer_id).copied().unwrap_or(0))
    }
}

pub(crate) struct WasmNetSession {
    pub(crate) session: RollbackSession<SimWorld, QueueTransport>,
    pub(crate) transport: QueueTransport,
    pub(crate) pending_events: Vec<RollbackEvent>,
}

impl WasmNetSession {
    fn record_events(&mut self, events: Vec<RollbackEvent>) {
        if let Some(profiler) = self.session.sim_mut().profiler_mut()
            && profiler.is_enabled()
        {
            for ev in &events {
                if let RollbackEvent::RollbackExecuted {
                    from_tick, depth, ..
                } = ev
                {
                    let start_us = profiler.now_us();
                    let end_us = profiler.now_us();
                    profiler.record_rollback_depth(Tick::new(*from_tick), *depth, start_us, end_us);
                }
            }
        }
        self.pending_events.extend(events);
    }
}

#[derive(Debug, Default, Deserialize)]
struct NetSessionCreateInput {
    level_id: Option<String>,
    seed: Option<u64>,
    num_players: Option<u8>,
    local_player_id: Option<u8>,
    max_rollback_ticks: Option<u32>,
    input_delay_ticks: Option<u32>,
    input_redundancy_frames: Option<u8>,
    sync_check_interval_ticks: Option<u32>,
    max_prediction_stall_ticks: Option<u32>,
    checkpoint_every: Option<u64>,
    max_retained: Option<usize>,
}

/// Creates a browser WebRTC rollback session handle (`>= 1`) backed by
/// [`aetheria_net::RollbackSession`] and an in-memory [`QueueTransport`].
///
/// Returns `0` with error JSON written to the result buffer on failure.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_create(config_ptr: *const u8, config_len: usize) -> u32 {
    let raw = match read_utf8_slice(config_ptr, config_len) {
        Ok(s) => s,
        Err(msg) => {
            with_state(|s| s.set_error(msg));
            return 0;
        }
    };
    let input: NetSessionCreateInput = if raw.trim().is_empty() {
        NetSessionCreateInput::default()
    } else {
        match serde_json::from_str(&raw) {
            Ok(cfg) => cfg,
            Err(err) => {
                with_state(|s| s.set_error(&format!("invalid net_session config JSON: {err}")));
                return 0;
            }
        }
    };

    let defaults = RollbackConfig::default();
    let config = RollbackConfig {
        num_players: input.num_players.unwrap_or(defaults.num_players),
        local_player_id: input.local_player_id.unwrap_or(defaults.local_player_id),
        max_rollback_ticks: input
            .max_rollback_ticks
            .unwrap_or(defaults.max_rollback_ticks),
        input_delay_ticks: input
            .input_delay_ticks
            .unwrap_or(defaults.input_delay_ticks),
        input_redundancy_frames: input
            .input_redundancy_frames
            .unwrap_or(defaults.input_redundancy_frames),
        sync_check_interval_ticks: input
            .sync_check_interval_ticks
            .unwrap_or(defaults.sync_check_interval_ticks),
        max_prediction_stall_ticks: input
            .max_prediction_stall_ticks
            .unwrap_or(defaults.max_prediction_stall_ticks),
    };
    if let Err(err) = config.validate() {
        with_state(|s| s.set_error(&err.to_string()));
        return 0;
    }

    let level_id = input
        .level_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LEVEL_ID)
        .to_string();
    let seed = input.seed.unwrap_or(0);
    let checkpoint_every = input.checkpoint_every.unwrap_or(1).max(1);
    let min_retained = (config.max_prediction_stall_ticks as usize)
        .saturating_add(config.max_rollback_ticks as usize)
        .saturating_add(16)
        .max(64);
    let max_retained = input.max_retained.unwrap_or(min_retained).max(min_retained);

    let sim = match build_blueprint_sim(&level_id, seed, checkpoint_every, max_retained) {
        Ok(s) => s,
        Err(err) => {
            with_state(|s| s.set_error(&err.to_string()));
            return 0;
        }
    };
    let spec_hash = sim.project().spec_hash.to_hex();
    let transport = QueueTransport::new(config.num_players);
    let session = match RollbackSession::new(sim, transport.clone(), config.clone()) {
        Ok(s) => s.with_seed(seed).with_spec_hash(spec_hash.clone()),
        Err(err) => {
            with_state(|s| s.set_error(&err.to_string()));
            return 0;
        }
    };

    with_state(|s| {
        let handle = s.alloc_handle();
        let tick = session.tick().as_u64();
        let hash = session.sim().last_hash().to_hex();
        let confirmed_state_tick = session.confirmed_state_tick().as_u64();
        let is_stalled = session.is_stalled();
        s.net_sessions.insert(
            handle,
            WasmNetSession {
                session,
                transport,
                pending_events: Vec::new(),
            },
        );
        s.set_result_json(&json!({
            "handle": handle,
            "level_id": level_id,
            "seed": seed,
            "spec_hash": spec_hash,
            "num_players": config.num_players,
            "local_player_id": config.local_player_id,
            "tick": tick,
            "hash": hash,
            "confirmed_state_tick": confirmed_state_tick,
            "is_stalled": is_stalled,
            "max_rollback_ticks": config.max_rollback_ticks,
            "input_delay_ticks": config.input_delay_ticks,
            "sync_check_interval_ticks": config.sync_check_interval_ticks,
        }));
        handle
    })
}

/// Advances rollback session `handle` by one fixed tick with the supplied local input.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_step(
    handle: u32,
    move_x: i32,
    move_y: i32,
    aim_x: i32,
    aim_y: i32,
    buttons: u32,
) -> usize {
    with_state(|s| {
        let Some(ns) = s.net_sessions.get_mut(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        let local_id = ns.session.config().local_player_id;
        let frame = InputFrame::new(
            local_id,
            move_x.clamp(-1, 1) as i8,
            move_y.clamp(-1, 1) as i8,
            aim_x.clamp(-32767, 32767) as i16,
            aim_y.clamp(-32767, 32767) as i16,
            (buttons & 0xFFFF) as u16,
        );
        match ns.session.advance_tick(frame) {
            Ok(events) => {
                let events_emitted = events.len();
                ns.record_events(events);
                let cues = ns.session.drain_presentation_cues();
                let tick = ns.session.tick().as_u64();
                let hash = ns.session.sim().last_hash().to_hex();
                let confirmed_state_tick = ns.session.confirmed_state_tick().as_u64();
                let is_stalled = ns.session.is_stalled();
                let outbound_packets = ns.transport.outbound_len();
                let events_pending = ns.pending_events.len();
                let stats = ns.session.stats();
                s.set_result_json(&json!({
                    "tick": tick,
                    "hash": hash,
                    "confirmed_state_tick": confirmed_state_tick,
                    "is_stalled": is_stalled,
                    "events_emitted": events_emitted,
                    "events_pending": events_pending,
                    "outbound_packets": outbound_packets,
                    "presentation_cues": cues,
                    "stats": stats,
                }))
            }
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Enqueues an inbound binary datagram from `peer_id` into rollback session `handle`'s
/// transport queue (matching `WebRtcTransport.pollRecv()`).
#[unsafe(no_mangle)]
pub extern "C" fn net_session_push_recv(
    handle: u32,
    peer_id: u32,
    packet_ptr: *const u8,
    packet_len: usize,
) -> usize {
    if peer_id > u32::from(u8::MAX) {
        return with_state(|s| s.set_error(&format!("invalid peer_id {peer_id}")));
    }
    if packet_len == 0 {
        return with_state(|s| s.set_error("empty packet payload"));
    }
    if packet_len > DEFAULT_MAX_PACKET_BYTES {
        return with_state(|s| {
            s.set_error(&format!(
                "ERR_PACKET_TOO_LARGE: packet size {packet_len} exceeds {DEFAULT_MAX_PACKET_BYTES}"
            ))
        });
    }
    let bytes = match read_bytes_slice(packet_ptr, packet_len) {
        Ok(b) => b,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    with_state(|s| {
        let Some(ns) = s.net_sessions.get_mut(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        let from_peer = peer_id as u8;
        match ns.transport.push_recv(from_peer, bytes) {
            Ok(queued_recv) => s.set_result_json(&json!({
                "ok": true,
                "peer_id": from_peer,
                "bytes": packet_len,
                "queued_recv": queued_recv,
            })),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Drains all outbound `(peer_id, bytes)` packets queued by rollback session `handle`
/// for transmission over the browser `WebRtcTransport`.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_drain_send(handle: u32) -> usize {
    with_state(|s| {
        let Some(ns) = s.net_sessions.get(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        let (drained, dropped_send_overflow) = ns.transport.drain_send();
        let packets: Vec<Value> = drained
            .into_iter()
            .map(|(peer_id, bytes)| {
                json!({
                    "peer_id": peer_id,
                    "bytes": bytes,
                })
            })
            .collect();
        let count = packets.len();
        s.set_result_json(&json!({
            "count": count,
            "packets": packets,
            "dropped_send_overflow": dropped_send_overflow,
        }))
    })
}

/// Polls incoming packets (triggering any needed rollback/checksum processing) and drains
/// all pending [`RollbackEvent`]s and deduplicated [`PresentationCue`]s.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_poll_events(handle: u32) -> usize {
    with_state(|s| {
        let Some(ns) = s.net_sessions.get_mut(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        if let Err(err) = ns.session.poll_network().map(|ev| ns.record_events(ev)) {
            return s.set_error(&err.to_string());
        }
        let events: Vec<RollbackEvent> = std::mem::take(&mut ns.pending_events);
        let cues = ns.session.drain_presentation_cues();
        let tick = ns.session.tick().as_u64();
        let hash = ns.session.sim().last_hash().to_hex();
        let confirmed_state_tick = ns.session.confirmed_state_tick().as_u64();
        let is_stalled = ns.session.is_stalled();
        let stats = ns.session.stats();
        s.set_result_json(&json!({
            "tick": tick,
            "hash": hash,
            "confirmed_state_tick": confirmed_state_tick,
            "is_stalled": is_stalled,
            "events": events,
            "presentation_cues": cues,
            "stats": stats,
        }))
    })
}

/// Destroys rollback session handle `handle`.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_destroy(handle: u32) {
    with_state(|s| {
        s.net_sessions.remove(&handle);
    });
}
