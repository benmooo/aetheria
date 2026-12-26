import {
  NetError,
  SIGNALING_VERSION,
  type DataChannelLike,
  type PeerConnectionFactory,
  type PeerConnectionLike,
  type PeerConnectionState,
  type PeerEntry,
  type SignalingMessage,
} from './types';

export interface PeerCallbacks {
  onSignal?: (message: SignalingMessage) => void;
  onStateChange: (entry: PeerEntry, next: PeerConnectionState) => void;
  onPacket: (peerId: number, payload: Uint8Array) => void;
}

export function normalizeBinaryPayload(data: unknown): Uint8Array | null {
  if (data instanceof ArrayBuffer) {
    return new Uint8Array(data.slice(0));
  }
  if (ArrayBuffer.isView(data)) {
    const view = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    return view.slice();
  }
  return null;
}

export function mapConnectionState(pcState: RTCPeerConnectionState | undefined): PeerConnectionState {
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

export function defaultPeerConnectionFactory(config: RTCConfiguration): PeerConnectionLike {
  if (typeof globalThis.RTCPeerConnection !== 'function') {
    throw new NetError(
      'ERR_WEBRTC_UNAVAILABLE',
      'RTCPeerConnection is not available in this runtime',
    );
  }
  return new globalThis.RTCPeerConnection(config) as unknown as PeerConnectionLike;
}

export function createPeerEntry(
  localPeerId: number,
  peerId: number,
  iceServers: RTCIceServer[],
  channelLabel: string,
  factory: PeerConnectionFactory,
  callbacks: PeerCallbacks,
): PeerEntry {
  const pc = factory({ iceServers: iceServers.map((s) => ({ ...s })) });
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
    callbacks.onSignal?.({
      version: SIGNALING_VERSION,
      kind: 'ice',
      fromPeerId: localPeerId,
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
      callbacks.onStateChange(entry, 'open');
      return;
    }
    const next = mapConnectionState(pc.connectionState);
    if (next !== 'open' || entry.channel?.readyState === 'open') {
      callbacks.onStateChange(entry, next);
    }
  };

  pc.ondatachannel = (ev) => {
    if (ev.channel.label === channelLabel || !entry.channel) {
      bindDataChannel(entry, ev.channel, callbacks);
    }
  };

  return entry;
}

export function bindDataChannel(
  entry: PeerEntry,
  channel: DataChannelLike,
  callbacks: PeerCallbacks,
): void {
  channel.binaryType = 'arraybuffer';
  entry.channel = channel;

  channel.onopen = () => {
    callbacks.onStateChange(entry, 'open');
  };
  channel.onclose = () => {
    callbacks.onStateChange(entry, 'closed');
  };
  channel.onerror = () => {
    callbacks.onStateChange(entry, 'failed');
  };
  channel.onmessage = (ev) => {
    const payload = normalizeBinaryPayload(ev.data);
    if (!payload) return;
    callbacks.onPacket(entry.peerId, payload);
  };

  if (channel.readyState === 'open') {
    callbacks.onStateChange(entry, 'open');
  }
}

export async function flushPendingIceCandidates(entry: PeerEntry): Promise<void> {
  if (entry.pendingIce.length === 0) return;
  const queued = entry.pendingIce.slice();
  entry.pendingIce.length = 0;
  for (const candidate of queued) {
    await entry.pc.addIceCandidate(candidate);
  }
}

export function closePeerEntry(entry: PeerEntry): void {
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
}

export function recordPeerRttSample(entry: PeerEntry, rttMs: number): void {
  if (!Number.isFinite(rttMs) || rttMs < 0) return;
  entry.rttMs = entry.hasRttSample ? entry.rttMs * 0.8 + rttMs * 0.2 : rttMs;
  entry.hasRttSample = true;
}

export async function refreshPeerEntryStats(entry: PeerEntry): Promise<void> {
  if (!entry.pc.getStats) return;
  const report = await entry.pc.getStats();
  report.forEach((stat) => {
    if (stat.type === 'candidate-pair' && (stat.state === 'succeeded' || stat.nominated === true)) {
      const rttSec = stat.currentRoundTripTime;
      if (typeof rttSec === 'number' && Number.isFinite(rttSec) && rttSec >= 0) {
        recordPeerRttSample(entry, rttSec * 1000);
      }
    }
  });
}
