/**
 * Thin browser WebRTC `RTCDataChannel` transport adapter matching `aetheria-net`'s
 * `NetTransport` trait and peer model (ADR-0012 §2.3).
 *
 * - Configures unreliable/unordered data channels (`ordered: false`, `maxRetransmits: 0`)
 *   appropriate for deterministic GGPO rollback input packets.
 * - Keeps signaling transport-agnostic with a minimal versioned JSON offer/answer/ICE
 *   envelope helper (`encodeSignalingMessage` / `decodeSignalingMessage`).
 * - Accepts pluggable `iceServers` (STUN/TURN) with zero hardcoded cloud vendors.
 * - Supports dependency injection for `RTCPeerConnection` factories so unit tests run
 *   purely offline in `bun test`.
 */

export {
  DEFAULT_DATA_CHANNEL_LABEL,
  DEFAULT_MAX_PACKET_BYTES,
  DEFAULT_MAX_RECV_QUEUE,
  DEFAULT_UNRELIABLE_CHANNEL_INIT,
  MAX_PEER_ID,
  NetError,
  SIGNALING_VERSION,
  type DataChannelLike,
  type NetErrorCode,
  type NetTransport,
  type PeerConnectionFactory,
  type PeerConnectionLike,
  type PeerConnectionState,
  type SignalingMessage,
  type WebRtcTransportConfig,
  type WebRtcTransportStats,
} from './webrtcTransport/types';

export {
  decodeSignalingMessage,
  encodeSignalingMessage,
} from './webrtcTransport/signaling';

export {
  WebRtcTransport,
  handleSignalingMessage,
} from './webrtcTransport/transport';
