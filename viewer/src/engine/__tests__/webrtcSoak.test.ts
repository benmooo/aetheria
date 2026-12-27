import { describe, expect, test } from 'bun:test';
import {
  DEFAULT_DATA_CHANNEL_LABEL,
  DEFAULT_UNRELIABLE_CHANNEL_INIT,
  WebRtcTransport,
  encodeSignalingMessage,
  handleSignalingMessage,
  type DataChannelLike,
  type PeerConnectionLike,
} from '../webrtcTransport';

interface QueuedPacket {
  deliverAtStep: number;
  payload: ArrayBuffer;
}

class FaultyMockDataChannel implements DataChannelLike {
  readonly label: string;
  readonly ordered?: boolean;
  readonly maxRetransmits?: number | null;
  readyState: RTCDataChannelState = 'open';
  binaryType: BinaryType = 'arraybuffer';
  onopen: ((ev: Event) => unknown) | null = null;
  onclose: ((ev: Event) => unknown) | null = null;
  onerror: ((ev: Event) => unknown) | null = null;
  onmessage: ((ev: MessageEvent<unknown>) => unknown) | null = null;
  remote: FaultyMockDataChannel | null = null;
  readonly queue: QueuedPacket[] = [];
  private seq = 0;
  step = 0;
  dropped = 0;
  reordered = 0;

  constructor(label: string, init?: RTCDataChannelInit) {
    this.label = label;
    this.ordered = init?.ordered;
    this.maxRetransmits = init?.maxRetransmits ?? null;
  }

  send(data: ArrayBuffer | ArrayBufferView): void {
    const copy =
      data instanceof ArrayBuffer
        ? data.slice(0)
        : new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice().buffer;
    this.seq += 1;
    // Deterministic 5% drop, periodic 2-step jitter/reorder.
    if (this.seq % 20 === 0) {
      this.dropped += 1;
      return;
    }
    const delay = this.seq % 7 === 0 ? 2 : 0;
    if (delay > 0) this.reordered += 1;
    this.remote?.queue.push({ deliverAtStep: this.step + delay, payload: copy });
  }

  flush(currentStep: number): void {
    this.step = currentStep;
    const ready: QueuedPacket[] = [];
    const pending: QueuedPacket[] = [];
    for (const pkt of this.queue) {
      if (pkt.deliverAtStep <= currentStep) ready.push(pkt);
      else pending.push(pkt);
    }
    this.queue.length = 0;
    this.queue.push(...pending);
    for (const pkt of ready) {
      this.onmessage?.({ data: pkt.payload } as MessageEvent<unknown>);
    }
  }

  close(): void {
    this.readyState = 'closed';
  }
}

class MockSoakPeerConnection implements PeerConnectionLike {
  connectionState: RTCPeerConnectionState = 'connected';
  remoteDescription: RTCSessionDescriptionInit | null = null;
  localDescription: RTCSessionDescriptionInit | null = null;
  onicecandidate: ((ev: { candidate: RTCIceCandidateInit | null }) => unknown) | null = null;
  onconnectionstatechange: ((ev: Event) => unknown) | null = null;
  ondatachannel: ((ev: { channel: DataChannelLike }) => unknown) | null = null;
  readonly createdChannels: FaultyMockDataChannel[] = [];

  constructor(private readonly initChannel?: FaultyMockDataChannel) {}

  createDataChannel(label: string, init?: RTCDataChannelInit): DataChannelLike {
    const ch = this.initChannel ?? new FaultyMockDataChannel(label, init);
    this.createdChannels.push(ch);
    return ch;
  }

  async createOffer(): Promise<RTCSessionDescriptionInit> {
    return { type: 'offer', sdp: 'v=0\r\no=soak-offer\r\n' };
  }

  async createAnswer(): Promise<RTCSessionDescriptionInit> {
    return { type: 'answer', sdp: 'v=0\r\no=soak-answer\r\n' };
  }

  async setLocalDescription(description?: RTCSessionDescriptionInit): Promise<void> {
    this.localDescription = description ?? null;
  }

  async setRemoteDescription(description: RTCSessionDescriptionInit): Promise<void> {
    this.remoteDescription = description;
  }

  async addIceCandidate(_candidate?: RTCIceCandidateInit | null): Promise<void> {}

  async getStats(): Promise<{ forEach: (cb: (stat: Record<string, unknown>) => void) => void }> {
    return {
      forEach: () => {},
    };
  }

  close(): void {
    this.connectionState = 'closed';
  }
}

interface EncodedCatchupPacket {
  magic: string;
  version: number;
  tick: number;
  checksum: number;
  payload: Uint8Array;
}

function encodeSnapshotCatchupFrame(tick: number, payload: Uint8Array): Uint8Array {
  let checksum = 0x811c9dc5;
  for (let i = 0; i < payload.length; i++) {
    checksum ^= payload[i]!;
    checksum = Math.imul(checksum, 0x01000193) >>> 0;
  }
  const out = new Uint8Array(4 + 2 + 4 + 4 + payload.length);
  out.set([0x41, 0x45, 0x53, 0x31], 0); // "AES1"
  const view = new DataView(out.buffer);
  view.setUint16(4, 1, true);
  view.setUint32(6, tick, true);
  view.setUint32(10, checksum, true);
  out.set(payload, 14);
  return out;
}

function decodeSnapshotCatchupFrame(bytes: Uint8Array): EncodedCatchupPacket {
  const magic = String.fromCharCode(bytes[0]!, bytes[1]!, bytes[2]!, bytes[3]!);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = view.getUint16(4, true);
  const tick = view.getUint32(6, true);
  const checksum = view.getUint32(10, true);
  const payload = bytes.slice(14);
  let actual = 0x811c9dc5;
  for (let i = 0; i < payload.length; i++) {
    actual ^= payload[i]!;
    actual = Math.imul(actual, 0x01000193) >>> 0;
  }
  if (magic !== 'AES1' || version !== 1 || actual !== checksum) {
    throw new Error('corrupt SnapshotCatchupFrame');
  }
  return { magic, version, tick, checksum, payload };
}

describe('WebRtcTransport multi-peer soak & SnapshotCatchupFrame handoff', () => {
  test('sustains 150-tick bidirectional soak with drop/reorder and late-join catch-up', async () => {
    const ch0 = new FaultyMockDataChannel(DEFAULT_DATA_CHANNEL_LABEL, DEFAULT_UNRELIABLE_CHANNEL_INIT);
    const ch1 = new FaultyMockDataChannel(DEFAULT_DATA_CHANNEL_LABEL, DEFAULT_UNRELIABLE_CHANNEL_INIT);
    ch0.remote = ch1;
    ch1.remote = ch0;

    const pcs1: MockSoakPeerConnection[] = [];
    const t0 = new WebRtcTransport({
      localPeerId: 0,
      peerConnectionFactory: () => new MockSoakPeerConnection(ch0),
    });
    const t1 = new WebRtcTransport({
      localPeerId: 1,
      peerConnectionFactory: () => {
        const pc = new MockSoakPeerConnection();
        pcs1.push(pc);
        return pc;
      },
    });

    const offer = await t0.connectPeer(1);
    const answer = await handleSignalingMessage(t1, encodeSignalingMessage(offer));
    await handleSignalingMessage(t0, encodeSignalingMessage(answer!));
    pcs1[0]!.ondatachannel?.({ channel: ch1 });
    ch0.onopen?.(new Event('open'));
    ch1.onopen?.(new Event('open'));

    let receivedBy0 = 0;
    let receivedBy1 = 0;
    let catchupVerified = false;
    const totalTicks = 150;

    for (let tick = 0; tick < totalTicks; tick++) {
      const p0 = new Uint8Array([0, tick & 0xff, (tick >> 8) & 0xff, tick % 7]);
      const p1 = new Uint8Array([1, tick & 0xff, (tick >> 8) & 0xff, tick % 5]);
      t0.send(1, p0);
      t1.send(0, p1);

      if (tick === 75) {
        const snapPayload = new Uint8Array([0x10, 0x20, 0x30, tick]);
        const catchup = encodeSnapshotCatchupFrame(tick, snapPayload);
        t0.send(1, catchup);
      }

      ch0.flush(tick);
      ch1.flush(tick);

      for (const [, data] of t0.pollRecv()) {
        expect(data[0]).toBe(1);
        receivedBy0 += 1;
      }
      for (const [, data] of t1.pollRecv()) {
        if (data.length >= 14 && data[0] === 0x41 && data[1] === 0x45) {
          const decoded = decodeSnapshotCatchupFrame(data);
          expect(decoded.magic).toBe('AES1');
          expect(decoded.tick).toBe(75);
          expect(decoded.payload[3]).toBe(75);
          catchupVerified = true;
        } else {
          expect(data[0]).toBe(0);
          receivedBy1 += 1;
        }
      }
    }

    ch0.flush(totalTicks + 5);
    ch1.flush(totalTicks + 5);
    receivedBy0 += t0.pollRecv().length;
    for (const [, data] of t1.pollRecv()) {
      if (data.length >= 14 && data[0] === 0x41 && data[1] === 0x45) {
        const decoded = decodeSnapshotCatchupFrame(data);
        expect(decoded.tick).toBe(75);
        catchupVerified = true;
      } else {
        receivedBy1 += 1;
      }
    }

    expect(ch0.dropped).toBeGreaterThan(0);
    expect(ch0.reordered).toBeGreaterThan(0);
    expect(receivedBy0).toBeGreaterThan(120);
    expect(receivedBy1).toBeGreaterThan(120);
    expect(catchupVerified).toBe(true);

    t0.closeAll();
    t1.closeAll();
  });
});
