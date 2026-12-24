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

interface PeerEntry {
  peerId: number;
  pc: PeerConnectionLike;
  channel: DataChannelLike | null;
  state: PeerConnectionState;
  remoteDescSet: boolean;
  pendingIce: RTCIceCandidateInit[];
  rttMs: number;
  hasRttSample: boolean;
}

function assertValidPeerId(peerId: number, label = 'peerId'): number {
  if (!Number.isInteger(peerId) || peerId < 0 || peerId > MAX_PEER_ID) {
    throw new NetError(
      'ERR_INVALID_PEER',
      `${label} must be an integer in 0..=${MAX_PEER_ID}, got ${String(peerId)}`,
    );
  }
  return peerId;
}

function normalizeBinaryPayload(data: unknown): Uint8Array | null {
  if (data instanceof ArrayBuffer) {
    return new Uint8Array(data.slice(0));
  }
  if (ArrayBuffer.isView(data)) {
    const view = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    return view.slice();
  }
  return null;
}

function mapConnectionState(pcState: RTCPeerConnectionState | undefined): PeerConnectionState {
  switch (pcState) {
    case 'new':
      return 'new';
    case 'connecting':
      return 'connecting';
    case 'connected':
      return 'open';
    case 'disconnected':
      return 'connecting';
    case 'failed':
      return 'failed';
    case 'closed':
      return 'closed';
    default:
      return 'new';
  }
}

function defaultPeerConnectionFactory(config: RTCConfiguration): PeerConnectionLike {
  if (typeof globalThis.RTCPeerConnection !== 'function') {
    throw new NetError(
      'ERR_WEBRTC_UNAVAILABLE',
      'RTCPeerConnection is not available in this runtime',
    );
  }
  return new globalThis.RTCPeerConnection(config) as unknown as PeerConnectionLike;
}

/** Validates and serializes a signaling message to compact JSON. */
export function encodeSignalingMessage(message: SignalingMessage): string {
  const validated = validateSignalingObject(message);
  return JSON.stringify(validated);
}

/** Parses and strictly validates a JSON signaling message (or pre-parsed object). */
export function decodeSignalingMessage(raw: string | unknown): SignalingMessage {
  let obj: unknown = raw;
  if (typeof raw === 'string') {
    try {
      obj = JSON.parse(raw);
    } catch (err) {
      throw new NetError(
        'ERR_SIGNALING_INVALID',
        `Invalid signaling JSON: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  }
  return validateSignalingObject(obj);
}

function validateSignalingObject(obj: unknown): SignalingMessage {
  if (obj === null || typeof obj !== 'object' || Array.isArray(obj)) {
    throw new NetError('ERR_SIGNALING_INVALID', 'Signaling message must be a JSON object');
  }
  const rec = obj as Record<string, unknown>;
  if (rec.version !== SIGNALING_VERSION) {
    throw new NetError(
      'ERR_SIGNALING_VERSION',
      `Unsupported signaling version: ${String(rec.version)} (expected ${SIGNALING_VERSION})`,
    );
  }
  const fromPeerId = assertValidPeerId(rec.fromPeerId as number, 'fromPeerId');
  const toPeerId = assertValidPeerId(rec.toPeerId as number, 'toPeerId');
  const kind = rec.kind;

  switch (kind) {
    case 'offer':
    case 'answer':
      if (typeof rec.sdp !== 'string' || rec.sdp.length === 0) {
        throw new NetError('ERR_SIGNALING_INVALID', `Signaling ${kind} requires non-empty sdp`);
      }
      return {
        version: SIGNALING_VERSION,
        kind,
        fromPeerId,
        toPeerId,
        sdp: rec.sdp,
      };
    case 'ice': {
      if (
        rec.candidate === null ||
        typeof rec.candidate !== 'object' ||
        Array.isArray(rec.candidate)
      ) {
        throw new NetError('ERR_SIGNALING_INVALID', 'Signaling ice message requires candidate object');
      }
      const cand = rec.candidate as RTCIceCandidateInit;
      if (cand.candidate !== undefined && typeof cand.candidate !== 'string') {
        throw new NetError('ERR_SIGNALING_INVALID', 'ICE candidate.candidate must be a string');
      }
      return {
        version: SIGNALING_VERSION,
        kind: 'ice',
        fromPeerId,
        toPeerId,
        candidate: {
          candidate: cand.candidate,
          sdpMid: cand.sdpMid,
          sdpMLineIndex: cand.sdpMLineIndex,
          usernameFragment: cand.usernameFragment,
        },
      };
    }
    case 'bye':
      if (rec.reason !== undefined && typeof rec.reason !== 'string') {
        throw new NetError('ERR_SIGNALING_INVALID', 'Signaling bye reason must be a string');
      }
      return {
        version: SIGNALING_VERSION,
        kind: 'bye',
        fromPeerId,
        toPeerId,
        ...(rec.reason !== undefined ? { reason: rec.reason } : {}),
      };
    default:
      throw new NetError('ERR_SIGNALING_INVALID', `Unknown signaling kind: ${String(kind)}`);
  }
}

/** Convenience helper applying any decoded offer/answer/ICE/bye signaling payload. */
export async function handleSignalingMessage(
  transport: WebRtcTransport,
  raw: string | SignalingMessage,
): Promise<SignalingMessage | null> {
  return transport.handleSignaling(raw);
}

/**
 * Browser `RTCDataChannel` implementation of `aetheria-net::NetTransport`.
 *
 * Manages up to 256 peer IDs (`0..=255`), buffers inbound binary packets for synchronous
 * `pollRecv()` draining on the fixed-timestep simulation tick, and buffers early ICE
 * candidates until the peer's remote SDP description has been applied.
 */
export class WebRtcTransport implements NetTransport {
  readonly localPeerId: number;
  readonly channelLabel: string;
  readonly channelInit: Readonly<RTCDataChannelInit>;
  readonly maxPacketBytes: number;
  readonly maxRecvQueue: number;

  private readonly iceServers: RTCIceServer[];
  private readonly factory: PeerConnectionFactory;
  private readonly onSignal?: (message: SignalingMessage) => void;
  private readonly onPeerStateChange?: (peerId: number, state: PeerConnectionState) => void;

  private readonly peers = new Map<number, PeerEntry>();
  private readonly recvQueue: Array<[number, Uint8Array]> = [];

  private packetsSent = 0;
  private packetsReceived = 0;
  private bytesSent = 0;
  private bytesReceived = 0;
  private droppedQueueOverflow = 0;
  private sendErrors = 0;

  constructor(config: WebRtcTransportConfig) {
    this.localPeerId = assertValidPeerId(config.localPeerId, 'localPeerId');
    this.iceServers = config.iceServers ? config.iceServers.map((s) => ({ ...s })) : [];
    this.channelLabel = config.channelLabel ?? DEFAULT_DATA_CHANNEL_LABEL;
    this.channelInit = {
      ...DEFAULT_UNRELIABLE_CHANNEL_INIT,
      ...config.channelInit,
    };
    this.maxPacketBytes = config.maxPacketBytes ?? DEFAULT_MAX_PACKET_BYTES;
    this.maxRecvQueue = config.maxRecvQueue ?? DEFAULT_MAX_RECV_QUEUE;
    this.factory = config.peerConnectionFactory ?? defaultPeerConnectionFactory;
    this.onSignal = config.onSignal;
    this.onPeerStateChange = config.onPeerStateChange;
  }

  /** Initiates an unreliable/unordered data channel + SDP offer to `peerId`. */
  async connectPeer(peerId: number): Promise<SignalingMessage> {
    this.assertRemotePeerId(peerId);
    const entry = this.getOrCreatePeer(peerId);
    if (!entry.channel) {
      const channel = entry.pc.createDataChannel(this.channelLabel, { ...this.channelInit });
      this.bindChannel(entry, channel);
    }
    this.setPeerState(entry, 'connecting');
    const offer = await entry.pc.createOffer();
    await entry.pc.setLocalDescription(offer);
    const message: SignalingMessage = {
      version: SIGNALING_VERSION,
      kind: 'offer',
      fromPeerId: this.localPeerId,
      toPeerId: peerId,
      sdp: offer.sdp ?? '',
    };
    if (!message.sdp) {
      throw new NetError('ERR_SIGNALING_INVALID', 'createOffer returned an empty SDP', peerId);
    }
    this.onSignal?.(message);
    return message;
  }

  /** Accepts a remote SDP offer and returns the matching SDP answer signaling payload. */
  async acceptOffer(rawOffer: string | SignalingMessage): Promise<SignalingMessage> {
    const msg = decodeSignalingMessage(rawOffer);
    if (msg.kind !== 'offer') {
      throw new NetError('ERR_SIGNALING_INVALID', `Expected offer message, got ${msg.kind}`);
    }
    this.assertTargetIsLocal(msg);
    const peerId = msg.fromPeerId;
    this.assertRemotePeerId(peerId);

    const entry = this.getOrCreatePeer(peerId);
    this.setPeerState(entry, 'connecting');
    await entry.pc.setRemoteDescription({ type: 'offer', sdp: msg.sdp });
    entry.remoteDescSet = true;
    await this.flushPendingIce(entry);

    const answer = await entry.pc.createAnswer();
    await entry.pc.setLocalDescription(answer);
    const response: SignalingMessage = {
      version: SIGNALING_VERSION,
      kind: 'answer',
      fromPeerId: this.localPeerId,
      toPeerId: peerId,
      sdp: answer.sdp ?? '',
    };
    if (!response.sdp) {
      throw new NetError('ERR_SIGNALING_INVALID', 'createAnswer returned an empty SDP', peerId);
    }
    this.onSignal?.(response);
    return response;
  }

  /** Applies a remote SDP answer to complete the handshake for `answer.fromPeerId`. */
  async applyAnswer(rawAnswer: string | SignalingMessage): Promise<void> {
    const msg = decodeSignalingMessage(rawAnswer);
    if (msg.kind !== 'answer') {
      throw new NetError('ERR_SIGNALING_INVALID', `Expected answer message, got ${msg.kind}`);
    }
    this.assertTargetIsLocal(msg);
    const entry = this.peers.get(msg.fromPeerId);
    if (!entry) {
      throw new NetError(
        'ERR_PEER_NOT_FOUND',
        `No pending peer connection for peer ${msg.fromPeerId}`,
        msg.fromPeerId,
      );
    }
    await entry.pc.setRemoteDescription({ type: 'answer', sdp: msg.sdp });
    entry.remoteDescSet = true;
    await this.flushPendingIce(entry);
  }

  /** Adds a remote ICE candidate immediately or queues it until remote SDP is set. */
  async addIceCandidate(peerId: number, candidate: RTCIceCandidateInit): Promise<void> {
    this.assertRemotePeerId(peerId);
    const entry = this.getOrCreatePeer(peerId);
    if (!entry.remoteDescSet) {
      entry.pendingIce.push({ ...candidate });
      return;
    }
    await entry.pc.addIceCandidate(candidate);
  }

  /** Dispatches any validated JSON or object signaling message (`offer` | `answer` | `ice` | `bye`). */
  async handleSignaling(raw: string | SignalingMessage): Promise<SignalingMessage | null> {
    const msg = decodeSignalingMessage(raw);
    this.assertTargetIsLocal(msg);
    switch (msg.kind) {
      case 'offer':
        return this.acceptOffer(msg);
      case 'answer':
        await this.applyAnswer(msg);
        return null;
      case 'ice':
        await this.addIceCandidate(msg.fromPeerId, msg.candidate);
        return null;
      case 'bye':
        this.closePeer(msg.fromPeerId);
        return null;
    }
  }

  /** Attaches a pre-created `RTCDataChannel` directly (for custom signaling or tests). */
  attachDataChannel(peerId: number, channel: DataChannelLike): void {
    this.assertRemotePeerId(peerId);
    const entry = this.getOrCreatePeer(peerId);
    this.bindChannel(entry, channel);
  }

  /**
   * Sends a binary packet to `peerId` over its unreliable/unordered data channel.
   * Mirrors `NetTransport::send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError>`.
   */
  send(peerId: number, packet: Uint8Array): void {
    assertValidPeerId(peerId);
    if (packet.byteLength > this.maxPacketBytes) {
      this.sendErrors += 1;
      throw new NetError(
        'ERR_PACKET_TOO_LARGE',
        `Packet size ${packet.byteLength} exceeds maxPacketBytes ${this.maxPacketBytes}`,
        peerId,
      );
    }
    const entry = this.peers.get(peerId);
    if (!entry) {
      this.sendErrors += 1;
      throw new NetError('ERR_PEER_NOT_FOUND', `Unknown peer ${peerId}`, peerId);
    }
    const channel = entry.channel;
    if (!channel || channel.readyState !== 'open') {
      this.sendErrors += 1;
      throw new NetError(
        'ERR_CHANNEL_NOT_OPEN',
        `Data channel for peer ${peerId} is not open (state=${channel?.readyState ?? 'none'})`,
        peerId,
      );
    }
    // Copy exact subarray bytes into a standalone ArrayBuffer so non-zero byteOffset never leaks data.
    const wireBytes = packet.slice();
    try {
      channel.send(wireBytes.buffer);
    } catch (err) {
      this.sendErrors += 1;
      throw new NetError(
        'ERR_SEND_FAILED',
        `Failed to send packet to peer ${peerId}: ${err instanceof Error ? err.message : String(err)}`,
        peerId,
      );
    }
    this.packetsSent += 1;
    this.bytesSent += wireBytes.byteLength;
  }

  /**
   * Drains all queued inbound packets in FIFO order.
   * Mirrors `NetTransport::poll_recv(&mut self) -> Vec<(u8, Vec<u8>)>`.
   */
  pollRecv(): Array<[number, Uint8Array]> {
    if (this.recvQueue.length === 0) {
      return [];
    }
    const drained = this.recvQueue.slice();
    this.recvQueue.length = 0;
    return drained;
  }

  /**
   * Returns the smoothed RTT estimate in whole milliseconds for `peerId` (`0` if unknown).
   * Mirrors `NetTransport::estimated_rtt_ms(&self, peer_id: u8) -> u32`.
   */
  estimatedRttMs(peerId: number): number {
    assertValidPeerId(peerId);
    const entry = this.peers.get(peerId);
    if (!entry) return 0;
    return Math.max(0, Math.round(entry.rttMs));
  }

  /** Feeds an RTT measurement sample (ms) into the peer's EWMA estimator. */
  recordRttSample(peerId: number, rttMs: number): void {
    assertValidPeerId(peerId);
    const entry = this.peers.get(peerId);
    if (!entry || !Number.isFinite(rttMs) || rttMs < 0) return;
    entry.rttMs = entry.hasRttSample ? entry.rttMs * 0.8 + rttMs * 0.2 : rttMs;
    entry.hasRttSample = true;
  }

  /** Polls WebRTC `candidate-pair` stats to update `estimatedRttMs` where supported. */
  async refreshPeerStats(peerId?: number): Promise<void> {
    const targets = peerId !== undefined ? [this.peers.get(assertValidPeerId(peerId))] : [...this.peers.values()];
    for (const entry of targets) {
      if (!entry?.pc.getStats) continue;
      const report = await entry.pc.getStats();
      report.forEach((stat) => {
        if (stat.type === 'candidate-pair' && (stat.state === 'succeeded' || stat.nominated === true)) {
          const rttSec = stat.currentRoundTripTime;
          if (typeof rttSec === 'number' && Number.isFinite(rttSec) && rttSec >= 0) {
            this.recordRttSample(entry.peerId, rttSec * 1000);
          }
        }
      });
    }
  }

  getPeerState(peerId: number): PeerConnectionState | null {
    assertValidPeerId(peerId);
    return this.peers.get(peerId)?.state ?? null;
  }

  /** Returns connected/pending peer IDs in ascending deterministic order. */
  getPeerIds(): number[] {
    return [...this.peers.keys()].sort((a, b) => a - b);
  }

  getStats(): WebRtcTransportStats {
    let openPeerCount = 0;
    for (const entry of this.peers.values()) {
      if (entry.channel?.readyState === 'open') {
        openPeerCount += 1;
      }
    }
    return {
      packetsSent: this.packetsSent,
      packetsReceived: this.packetsReceived,
      bytesSent: this.bytesSent,
      bytesReceived: this.bytesReceived,
      droppedQueueOverflow: this.droppedQueueOverflow,
      sendErrors: this.sendErrors,
      peerCount: this.peers.size,
      openPeerCount,
    };
  }

  /** Closes a single peer connection and optionally emits a `bye` signaling message. */
  closePeer(peerId: number, emitByeReason?: string): void {
    assertValidPeerId(peerId);
    const entry = this.peers.get(peerId);
    if (!entry) return;
    this.peers.delete(peerId);
    if (emitByeReason !== undefined) {
      this.onSignal?.({
        version: SIGNALING_VERSION,
        kind: 'bye',
        fromPeerId: this.localPeerId,
        toPeerId: peerId,
        reason: emitByeReason,
      });
    }
    if (entry.channel) {
      entry.channel.onopen = null;
      entry.channel.onmessage = null;
      entry.channel.onclose = null;
      entry.channel.onerror = null;
      entry.channel.close();
    }
    entry.pc.onicecandidate = null;
    entry.pc.onconnectionstatechange = null;
    entry.pc.ondatachannel = null;
    entry.pc.close();
    this.setPeerState(entry, 'closed');
  }

  /** Closes all peer connections and clears queued inbound packets. */
  closeAll(): void {
    for (const peerId of this.getPeerIds()) {
      this.closePeer(peerId);
    }
    this.recvQueue.length = 0;
  }

  private assertRemotePeerId(peerId: number): void {
    assertValidPeerId(peerId);
    if (peerId === this.localPeerId) {
      throw new NetError(
        'ERR_INVALID_PEER',
        `Cannot connect peer ${peerId} to localPeerId ${this.localPeerId}`,
        peerId,
      );
    }
  }

  private assertTargetIsLocal(msg: SignalingMessage): void {
    if (msg.toPeerId !== this.localPeerId) {
      throw new NetError(
        'ERR_SIGNALING_INVALID',
        `Signaling message addressed to peer ${msg.toPeerId}, expected localPeerId ${this.localPeerId}`,
        msg.toPeerId,
      );
    }
  }

  private getOrCreatePeer(peerId: number): PeerEntry {
    const existing = this.peers.get(peerId);
    if (existing) return existing;

    const pc = this.factory({ iceServers: this.iceServers.map((s) => ({ ...s })) });
    const entry: PeerEntry = {
      peerId,
      pc,
      channel: null,
      state: 'new',
      remoteDescSet: false,
      pendingIce: [],
      rttMs: 0,
      hasRttSample: false,
    };

    pc.onicecandidate = (ev) => {
      if (!ev.candidate) return;
      this.onSignal?.({
        version: SIGNALING_VERSION,
        kind: 'ice',
        fromPeerId: this.localPeerId,
        toPeerId: peerId,
        candidate: {
          candidate: ev.candidate.candidate,
          sdpMid: ev.candidate.sdpMid,
          sdpMLineIndex: ev.candidate.sdpMLineIndex,
          usernameFragment: ev.candidate.usernameFragment,
        },
      });
    };

    pc.onconnectionstatechange = () => {
      if (entry.channel?.readyState === 'open' && pc.connectionState === 'connected') {
        this.setPeerState(entry, 'open');
        return;
      }
      const next = mapConnectionState(pc.connectionState);
      if (next !== 'open' || entry.channel?.readyState === 'open') {
        this.setPeerState(entry, next);
      }
    };

    pc.ondatachannel = (ev) => {
      if (ev.channel.label === this.channelLabel || !entry.channel) {
        this.bindChannel(entry, ev.channel);
      }
    };

    this.peers.set(peerId, entry);
    return entry;
  }

  private bindChannel(entry: PeerEntry, channel: DataChannelLike): void {
    channel.binaryType = 'arraybuffer';
    entry.channel = channel;

    channel.onopen = () => {
      this.setPeerState(entry, 'open');
    };
    channel.onclose = () => {
      this.setPeerState(entry, 'closed');
    };
    channel.onerror = () => {
      this.setPeerState(entry, 'failed');
    };
    channel.onmessage = (ev) => {
      const payload = normalizeBinaryPayload(ev.data);
      if (!payload) return;
      this.packetsReceived += 1;
      this.bytesReceived += payload.byteLength;
      if (this.recvQueue.length >= this.maxRecvQueue) {
        this.recvQueue.shift();
        this.droppedQueueOverflow += 1;
      }
      this.recvQueue.push([entry.peerId, payload]);
    };

    if (channel.readyState === 'open') {
      this.setPeerState(entry, 'open');
    }
  }

  private async flushPendingIce(entry: PeerEntry): Promise<void> {
    if (entry.pendingIce.length === 0) return;
    const queued = entry.pendingIce.slice();
    entry.pendingIce.length = 0;
    for (const candidate of queued) {
      await entry.pc.addIceCandidate(candidate);
    }
  }

  private setPeerState(entry: PeerEntry, next: PeerConnectionState): void {
    if (entry.state === next) return;
    entry.state = next;
    this.onPeerStateChange?.(entry.peerId, next);
  }
}
