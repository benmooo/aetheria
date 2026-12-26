import {
  bindDataChannel,
  closePeerEntry,
  createPeerEntry,
  defaultPeerConnectionFactory,
  flushPendingIceCandidates,
  recordPeerRttSample,
  refreshPeerEntryStats,
  type PeerCallbacks,
} from './peer';
import { assertTargetIsLocal, decodeSignalingMessage } from './signaling';
import {
  DEFAULT_DATA_CHANNEL_LABEL,
  DEFAULT_MAX_PACKET_BYTES,
  DEFAULT_MAX_RECV_QUEUE,
  DEFAULT_UNRELIABLE_CHANNEL_INIT,
  NetError,
  SIGNALING_VERSION,
  assertValidPeerId,
  type DataChannelLike,
  type NetTransport,
  type PeerConnectionFactory,
  type PeerConnectionState,
  type PeerEntry,
  type SignalingMessage,
  type WebRtcTransportConfig,
  type WebRtcTransportStats,
} from './types';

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
  private readonly peerCallbacks: PeerCallbacks;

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
    this.peerCallbacks = {
      onSignal: this.onSignal,
      onStateChange: (entry, next) => this.setPeerState(entry, next),
      onPacket: (peerId, payload) => this.enqueueInboundPacket(peerId, payload),
    };
  }

  /** Initiates an unreliable/unordered data channel + SDP offer to `peerId`. */
  async connectPeer(peerId: number): Promise<SignalingMessage> {
    this.assertRemotePeerId(peerId);
    const entry = this.getOrCreatePeer(peerId);
    if (!entry.channel) {
      const channel = entry.pc.createDataChannel(this.channelLabel, { ...this.channelInit });
      bindDataChannel(entry, channel, this.peerCallbacks);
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
    assertTargetIsLocal(msg, this.localPeerId);
    const peerId = msg.fromPeerId;
    this.assertRemotePeerId(peerId);

    const entry = this.getOrCreatePeer(peerId);
    this.setPeerState(entry, 'connecting');
    await entry.pc.setRemoteDescription({ type: 'offer', sdp: msg.sdp });
    entry.remoteDescSet = true;
    await flushPendingIceCandidates(entry);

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
    assertTargetIsLocal(msg, this.localPeerId);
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
    await flushPendingIceCandidates(entry);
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
    assertTargetIsLocal(msg, this.localPeerId);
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
    bindDataChannel(entry, channel, this.peerCallbacks);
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
    if (!entry) return;
    recordPeerRttSample(entry, rttMs);
  }

  /** Polls WebRTC `candidate-pair` stats to update `estimatedRttMs` where supported. */
  async refreshPeerStats(peerId?: number): Promise<void> {
    const targets =
      peerId !== undefined ? [this.peers.get(assertValidPeerId(peerId))] : [...this.peers.values()];
    for (const entry of targets) {
      if (!entry) continue;
      await refreshPeerEntryStats(entry);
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
    closePeerEntry(entry);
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

  private getOrCreatePeer(peerId: number): PeerEntry {
    const existing = this.peers.get(peerId);
    if (existing) return existing;

    const entry = createPeerEntry(
      this.localPeerId,
      peerId,
      this.iceServers,
      this.channelLabel,
      this.factory,
      this.peerCallbacks,
    );
    this.peers.set(peerId, entry);
    return entry;
  }

  private enqueueInboundPacket(peerId: number, payload: Uint8Array): void {
    this.packetsReceived += 1;
    this.bytesReceived += payload.byteLength;
    if (this.recvQueue.length >= this.maxRecvQueue) {
      this.recvQueue.shift();
      this.droppedQueueOverflow += 1;
    }
    this.recvQueue.push([peerId, payload]);
  }

  private setPeerState(entry: PeerEntry, next: PeerConnectionState): void {
    if (entry.state === next) return;
    entry.state = next;
    this.onPeerStateChange?.(entry.peerId, next);
  }
}
