//! Deterministic rollback netcode (`RollbackSession`), pluggable transports
//! (`SimFaultTransport`, feature-gated native `UdpTransport`), presentation cue
//! deduplication, and `*.netrepro.json` verification for Aetheria (ADR-0012 §2).

mod config;
mod cue_buffer;
mod error;
mod protocol;
mod repro;
mod session;
mod snapshot_delta;
mod spectator;
mod telemetry;
mod transport;

#[cfg(all(feature = "udp-transport", not(target_arch = "wasm32")))]
mod udp;

pub use config::{FaultProfile, MAX_PLAYERS, MIN_PLAYERS, NetReproRollbackConfig, RollbackConfig};
pub use cue_buffer::{CueDedupBuffer, CueKey};
pub use error::NetError;
pub use protocol::{
    ChecksumFrame, InputPacket, MAX_REDUNDANT_FRAMES_PER_PACKET, NetPacket, WIRE_MAGIC,
    WIRE_PROTOCOL_VERSION, decode_packet, encode_packet,
};
pub use repro::{NETREPRO_FORMAT_VERSION, NetReproBundle, NetReproVerifyReport, verify_net_repro};
pub use session::{RollbackEvent, RollbackSession, RollbackStats};
pub use snapshot_delta::{
    MAX_SNAPSHOT_DELTA_BYTES, MAX_SNAPSHOT_DELTA_OPS, NetSnapshotDelta, SNAPSHOT_DELTA_MAGIC,
    SNAPSHOT_DELTA_VERSION, decode_snapshot_delta, encode_snapshot_delta,
};
pub use spectator::{
    CATCHUP_FRAME_MAGIC, CATCHUP_FRAME_VERSION, ConfirmedTickInputs, MAX_SNAPSHOT_BYTES,
    MAX_SPECTATOR_BUFFERED_TICKS, SnapshotCatchupFrame, SpectatorSession, SpectatorStatus,
};
pub use telemetry::{
    ChecksumDeltaRecord, DEFAULT_MAX_CHECKSUM_DELTAS, NetTelemetry, NetTelemetrySnapshot,
};
pub use transport::{
    FAULT_RNG_DOMAIN, NetTransport, SimFaultMesh, SimFaultStats, SimFaultTransport,
};

#[cfg(all(feature = "udp-transport", not(target_arch = "wasm32")))]
pub use udp::{MAX_UDP_PACKET_BYTES, UdpTransport};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-net"
}
