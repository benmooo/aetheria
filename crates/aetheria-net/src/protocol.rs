//! Wire packet definitions and deterministic `postcard` framing for `aetheria-net`.

use aetheria_math::{StateHash, Tick};
use aetheria_sim::InputFrame;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::NetError;

/// Current wire protocol format version.
pub const WIRE_PROTOCOL_VERSION: u16 = 1;

/// Magic prefix identifying `aetheria-net` wire datagrams.
pub const WIRE_MAGIC: [u8; 4] = *b"AEN1";

/// Maximum redundant frames packed into a single [`InputPacket`] during loss recovery.
pub const MAX_REDUNDANT_FRAMES_PER_PACKET: usize = 32;

/// Periodic `BLAKE3` state checksum frame exchanged between peers (ADR-0012 §2.1).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChecksumFrame {
    /// Player ID emitting this checksum.
    pub player_id: u8,
    /// Confirmed simulation tick represented by `hash`.
    pub tick: Tick,
    /// Canonical `BLAKE3` simulation state hash at `tick`.
    pub hash: StateHash,
}

/// Redundant input frame batch sent from one peer to another.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InputPacket {
    /// Originating player ID.
    pub player_id: u8,
    /// Simulation tick of the **first** frame in `frames` (frames are contiguous).
    pub start_tick: Tick,
    /// Highest contiguous tick already confirmed by the sender for the recipient, if known.
    pub ack_tick: Option<Tick>,
    /// Contiguous quantized input frames for `start_tick..start_tick + frames.len()`.
    pub frames: Vec<InputFrame>,
}

impl InputPacket {
    /// Iterates over `(tick, InputFrame)` pairs contained in this packet.
    pub fn entries(&self) -> impl Iterator<Item = (Tick, InputFrame)> + '_ {
        self.frames
            .iter()
            .copied()
            .enumerate()
            .map(move |(offset, frame)| (self.start_tick.saturating_add(offset as u64), frame))
    }

    /// Returns the newest tick carried by this packet, or `None` if `frames` is empty.
    #[must_use]
    pub fn latest_tick(&self) -> Option<Tick> {
        if self.frames.is_empty() {
            None
        } else {
            Some(
                self.start_tick
                    .saturating_add((self.frames.len() - 1) as u64),
            )
        }
    }
}

/// Top-level datagram enum encoded with `postcard` behind [`WIRE_MAGIC`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum NetPacket {
    /// Redundant quantized input frames.
    Input(InputPacket),
    /// Periodic `BLAKE3` state checksum verification frame.
    Checksum(ChecksumFrame),
    /// Lightweight RTT probe carrying sender monotonic timestamp (ms).
    Ping {
        /// Probe sequence number.
        seq: u32,
        /// Sender monotonic timestamp in milliseconds.
        sent_ms: u64,
    },
    /// Reply echoing a [`NetPacket::Ping`] timestamp.
    Pong {
        /// Echoed probe sequence number.
        seq: u32,
        /// Echoed sender timestamp in milliseconds.
        sent_ms: u64,
    },
    /// Explicit acknowledgement of contiguous frames received from recipient.
    Ack {
        /// Player ID sending the acknowledgement.
        player_id: u8,
        /// Highest contiguous tick received from the destination peer.
        contiguous_tick: Tick,
    },
}

/// Versioned envelope serialized on the wire.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct WireEnvelope {
    version: u16,
    packet: NetPacket,
}

/// Encodes a [`NetPacket`] into a framed `postcard` byte vector.
pub fn encode_packet(packet: &NetPacket) -> Result<Vec<u8>, NetError> {
    let env = WireEnvelope {
        version: WIRE_PROTOCOL_VERSION,
        packet: packet.clone(),
    };
    let payload = postcard::to_allocvec(&env).map_err(|e| NetError::Codec(e.to_string()))?;
    let mut out = Vec::with_capacity(WIRE_MAGIC.len() + payload.len());
    out.extend_from_slice(&WIRE_MAGIC);
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes a framed `postcard` datagram back into a [`NetPacket`].
pub fn decode_packet(bytes: &[u8]) -> Result<NetPacket, NetError> {
    if bytes.len() < WIRE_MAGIC.len() || bytes[..WIRE_MAGIC.len()] != WIRE_MAGIC {
        return Err(NetError::Codec("missing or invalid AEN1 magic".to_string()));
    }
    let env: WireEnvelope = postcard::from_bytes(&bytes[WIRE_MAGIC.len()..])
        .map_err(|e| NetError::Codec(e.to_string()))?;
    if env.version != WIRE_PROTOCOL_VERSION {
        return Err(NetError::UnsupportedVersion {
            actual: env.version,
            expected: WIRE_PROTOCOL_VERSION,
        });
    }
    Ok(env.packet)
}
