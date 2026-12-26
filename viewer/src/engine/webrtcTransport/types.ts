export const SIGNALING_VERSION = 1;
export const DEFAULT_DATA_CHANNEL_LABEL = 'aetheria-rollback';
export const DEFAULT_MAX_PACKET_BYTES = 1200;
export const DEFAULT_MAX_RECV_QUEUE = 1024;
export const MAX_PEER_ID = 255;

/** Unreliable/unordered SCTP configuration matching UDP rollback transport semantics. */
export const DEFAULT_UNRELIABLE_CHANNEL_INIT: Readonly<RTCDataChannelInit> = {
  ordered: false,
  maxRetransmits: 0,
};

export type NetErrorCode =
  | 'ERR_INVALID_PEER'
  | 'ERR_PEER_NOT_FOUND'
  | 'ERR_CHANNEL_NOT_OPEN'
  | 'ERR_PACKET_TOO_LARGE'
  | 'ERR_SEND_FAILED'
  | 'ERR_SIGNALING_INVALID'
  | 'ERR_SIGNALING_VERSION'
  | 'ERR_WEBRTC_UNAVAILABLE';

export class NetError extends Error {
  readonly code: NetErrorCode;
  readonly peerId?: number;

  constructor(code: NetErrorCode, message: string, peerId?: number) {
    super(message);
    this.name = 'NetError';
    this.code = code;
    this.peerId = peerId;
  }
}

/** TypeScript mirror of Rust `aetheria_net::NetTransport`. */
export interface NetTransport {
  send(peerId: number, packet: Uint8Array): void;
  pollRecv(): Array<[number, Uint8Array]>;
  estimatedRttMs(peerId: number): number;
}

export type PeerConnectionState =
  | 'new'
  | 'connecting'
  | 'open'
  | 'closing'
  | 'closed'
  | 'failed';

export type SignalingMessage =
  | {
      version: typeof SIGNALING_VERSION;
      kind: 'offer';
      fromPeerId: number;
      toPeerId: number;
      sdp: string;
    }
  | {
      version: typeof SIGNALING_VERSION;
      kind: 'answer';
      fromPeerId: number;
      toPeerId: number;
      sdp: string;
    }
  | {
      version: typeof SIGNALING_VERSION;
      kind: 'ice';
      fromPeerId: number;
      toPeerId: number;
      candidate: RTCIceCandidateInit;
    }
  | {
      version: typeof SIGNALING_VERSION;
      kind: 'bye';
      fromPeerId: number;
      toPeerId: number;
      reason?: string;
    };

/** Minimal structural subset of `RTCDataChannel` for browser & mock compatibility. */
export interface DataChannelLike {
  readonly label: string;
  readonly readyState: RTCDataChannelState;
  readonly ordered?: boolean;
  readonly maxRetransmits?: number | null;
  binaryType: BinaryType;
  onopen: ((ev: Event) => unknown) | null;
  onclose: ((ev: Event) => unknown) | null;
  onerror: ((ev: Event) => unknown) | null;
  onmessage: ((ev: MessageEvent<unknown>) => unknown) | null;
  send(data: ArrayBuffer | ArrayBufferView): void;
  close(): void;
}

/** Minimal structural subset of `RTCPeerConnection` for browser & mock compatibility. */
export interface PeerConnectionLike {
  readonly connectionState?: RTCPeerConnectionState;
  readonly remoteDescription?: RTCSessionDescriptionInit | null;
  onicecandidate: ((ev: { candidate: RTCIceCandidateInit | null }) => unknown) | null;
  onconnectionstatechange: ((ev: Event) => unknown) | null;
  ondatachannel: ((ev: { channel: DataChannelLike }) => unknown) | null;
  createDataChannel(label: string, init?: RTCDataChannelInit): DataChannelLike;
  createOffer(): Promise<RTCSessionDescriptionInit>;
  createAnswer(): Promise<RTCSessionDescriptionInit>;
  setLocalDescription(description?: RTCSessionDescriptionInit): Promise<void>;
  setRemoteDescription(description: RTCSessionDescriptionInit): Promise<void>;
  addIceCandidate(candidate?: RTCIceCandidateInit | null): Promise<void>;
  getStats?: () => Promise<{ forEach: (cb: (stat: Record<string, unknown>) => void) => void }>;
  close(): void;
}

export type PeerConnectionFactory = (config: RTCConfiguration) => PeerConnectionLike;

export interface WebRtcTransportConfig {
  localPeerId: number;
  iceServers?: RTCIceServer[];
  channelLabel?: string;
  channelInit?: RTCDataChannelInit;
  maxPacketBytes?: number;
  maxRecvQueue?: number;
  peerConnectionFactory?: PeerConnectionFactory;
  onSignal?: (message: SignalingMessage) => void;
  onPeerStateChange?: (peerId: number, state: PeerConnectionState) => void;
}

export interface WebRtcTransportStats {
  packetsSent: number;
  packetsReceived: number;
  bytesSent: number;
  bytesReceived: number;
  droppedQueueOverflow: number;
  sendErrors: number;
  peerCount: number;
  openPeerCount: number;
}

export interface PeerEntry {
  peerId: number;
  pc: PeerConnectionLike;
  channel: DataChannelLike | null;
  state: PeerConnectionState;
  remoteDescSet: boolean;
  pendingIce: RTCIceCandidateInit[];
  rttMs: number;
  hasRttSample: boolean;
}

export function assertValidPeerId(peerId: number, label = 'peerId'): number {
  if (!Number.isInteger(peerId) || peerId < 0 || peerId > MAX_PEER_ID) {
    throw new NetError(
      'ERR_INVALID_PEER',
      `${label} must be an integer in 0..=${MAX_PEER_ID}, got ${String(peerId)}`,
    );
  }
  return peerId;
}
