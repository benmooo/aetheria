import { describe, expect, test } from 'bun:test';
import {
  DEFAULT_DATA_CHANNEL_LABEL,
  DEFAULT_UNRELIABLE_CHANNEL_INIT,
  NetError,
  SIGNALING_VERSION,
  WebRtcTransport,
  decodeSignalingMessage,
  encodeSignalingMessage,
  handleSignalingMessage,
  type DataChannelLike,
  type PeerConnectionLike,
  type PeerConnectionState,
  type SignalingMessage,
} from '../webrtcTransport';

class MockDataChannel implements DataChannelLike {
  readonly label: string;
  readonly ordered?: boolean;
  readonly maxRetransmits?: number | null;
  readyState: RTCDataChannelState = 'connecting';
  binaryType: BinaryType = 'blob';
  onopen: ((ev: Event) => unknown) | null = null;
  onclose: ((ev: Event) => unknown) | null = null;
  onerror: ((ev: Event) => unknown) | null = null;
  onmessage: ((ev: MessageEvent<unknown>) => unknown) | null = null;
  sent: ArrayBuffer[] = [];
  remote: MockDataChannel | null = null;
  closed = false;

  constructor(label: string, init?: RTCDataChannelInit) {
    this.label = label;
    this.ordered = init?.ordered;
    this.maxRetransmits = init?.maxRetransmits ?? null;
  }

  open(): void {
    this.readyState = 'open';
    this.onopen?.(new Event('open'));
  }

  send(data: ArrayBuffer | ArrayBufferView): void {
    if (this.readyState !== 'open') {
      throw new Error('channel not open');
    }
    const copy =
      data instanceof ArrayBuffer
        ? data.slice(0)
        : new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice().buffer;
    this.sent.push(copy);
    if (this.remote && this.remote.readyState === 'open') {
      this.remote.onmessage?.({ data: copy.slice(0) } as MessageEvent<unknown>);
    }
  }

  close(): void {
    this.closed = true;
    this.readyState = 'closed';
  }
}

class MockPeerConnection implements PeerConnectionLike {
  connectionState: RTCPeerConnectionState = 'new';
  remoteDescription: RTCSessionDescriptionInit | null = null;
  localDescription: RTCSessionDescriptionInit | null = null;
  onicecandidate: ((ev: { candidate: RTCIceCandidateInit | null }) => unknown) | null = null;
  onconnectionstatechange: ((ev: Event) => unknown) | null = null;
  ondatachannel: ((ev: { channel: DataChannelLike }) => unknown) | null = null;

  readonly config: RTCConfiguration;
  readonly createdChannels: Array<{ channel: MockDataChannel; init?: RTCDataChannelInit }> = [];
  readonly addedIceCandidates: RTCIceCandidateInit[] = [];
  closed = false;
  statsEntries: Array<Record<string, unknown>> = [];

  constructor(config: RTCConfiguration) {
    this.config = config;
  }

  createDataChannel(label: string, init?: RTCDataChannelInit): DataChannelLike {
    const ch = new MockDataChannel(label, init);
    this.createdChannels.push({ channel: ch, init });
    return ch;
  }

  async createOffer(): Promise<RTCSessionDescriptionInit> {
    return { type: 'offer', sdp: 'v=0\r\no=mock-offer\r\n' };
  }

  async createAnswer(): Promise<RTCSessionDescriptionInit> {
    return { type: 'answer', sdp: 'v=0\r\no=mock-answer\r\n' };
  }

  async setLocalDescription(description?: RTCSessionDescriptionInit): Promise<void> {
    this.localDescription = description ?? null;
  }

  async setRemoteDescription(description: RTCSessionDescriptionInit): Promise<void> {
    this.remoteDescription = description;
  }

  async addIceCandidate(candidate?: RTCIceCandidateInit | null): Promise<void> {
    if (candidate) {
      this.addedIceCandidates.push(candidate);
    }
  }

  async getStats(): Promise<{ forEach: (cb: (stat: Record<string, unknown>) => void) => void }> {
    return {
      forEach: (cb) => {
        for (const stat of this.statsEntries) cb(stat);
      },
    };
  }

  close(): void {
    this.closed = true;
    this.connectionState = 'closed';
  }
}

describe('signaling JSON helpers', () => {
  test('round-trips offer, answer, ice, and bye messages', () => {
    const messages: SignalingMessage[] = [
      {
        version: SIGNALING_VERSION,
        kind: 'offer',
        fromPeerId: 0,
        toPeerId: 1,
        sdp: 'v=0\r\n',
      },
      {
        version: SIGNALING_VERSION,
        kind: 'answer',
        fromPeerId: 1,
        toPeerId: 0,
        sdp: 'v=0\r\na=sendrecv\r\n',
      },
      {
        version: SIGNALING_VERSION,
        kind: 'ice',
        fromPeerId: 0,
        toPeerId: 1,
        candidate: { candidate: 'candidate:1 1 UDP 2122260223 127.0.0.1 5000 typ host', sdpMid: '0', sdpMLineIndex: 0 },
      },
      {
        version: SIGNALING_VERSION,
        kind: 'bye',
        fromPeerId: 1,
        toPeerId: 0,
        reason: 'session_complete',
      },
    ];

    for (const msg of messages) {
      const json = encodeSignalingMessage(msg);
      const decoded = decodeSignalingMessage(json);
      expect(decoded).toEqual(msg);
    }
  });

  test('rejects invalid JSON, unsupported versions, out-of-range peer IDs, and missing fields', () => {
    expect(() => decodeSignalingMessage('{bad json')).toThrow(NetError);
    expect(() =>
      decodeSignalingMessage({
        version: 99,
        kind: 'offer',
        fromPeerId: 0,
        toPeerId: 1,
        sdp: 'v=0',
      }),
    ).toThrow(NetError);
    expect(() =>
      decodeSignalingMessage({
        version: SIGNALING_VERSION,
        kind: 'offer',
        fromPeerId: 256,
        toPeerId: 1,
        sdp: 'v=0',
      }),
    ).toThrow(NetError);
    expect(() =>
      decodeSignalingMessage({
        version: SIGNALING_VERSION,
        kind: 'offer',
        fromPeerId: 0,
        toPeerId: 1,
        sdp: '',
      }),
    ).toThrow(NetError);
    expect(() =>
      decodeSignalingMessage({
        version: SIGNALING_VERSION,
        kind: 'ice',
        fromPeerId: 0,
        toPeerId: 1,
        candidate: null,
      }),
    ).toThrow(NetError);
  });
});

describe('WebRtcTransport NetTransport adapter', () => {
  test('performs full offer/answer/ICE signaling with unreliable/unordered channel and exchanges binary packets', async () => {
    const peer0Pcs: MockPeerConnection[] = [];
    const peer1Pcs: MockPeerConnection[] = [];
    const peer0States: Array<[number, PeerConnectionState]> = [];
    const peer0Signals: SignalingMessage[] = [];
    const peer1Signals: SignalingMessage[] = [];

    const iceServers: RTCIceServer[] = [{ urls: 'stun:stun.example.org:3478' }];
    const p0 = new WebRtcTransport({
      localPeerId: 0,
      iceServers,
      peerConnectionFactory: (cfg) => {
        const pc = new MockPeerConnection(cfg);
        peer0Pcs.push(pc);
        return pc;
      },
      onSignal: (m) => peer0Signals.push(m),
      onPeerStateChange: (id, st) => peer0States.push([id, st]),
    });

    const p1 = new WebRtcTransport({
      localPeerId: 1,
      iceServers,
      peerConnectionFactory: (cfg) => {
        const pc = new MockPeerConnection(cfg);
        peer1Pcs.push(pc);
        return pc;
      },
      onSignal: (m) => peer1Signals.push(m),
    });

    // Initiator creates unreliable/unordered channel matching UDP rollback semantics.
    const offer = await p0.connectPeer(1);
    expect(offer.kind).toBe('offer');
    expect(peer0Pcs[0].config.iceServers).toEqual(iceServers);
    expect(peer0Pcs[0].createdChannels[0].channel.label).toBe(DEFAULT_DATA_CHANNEL_LABEL);
    expect(peer0Pcs[0].createdChannels[0].init).toEqual(DEFAULT_UNRELIABLE_CHANNEL_INIT);
    expect(peer0Pcs[0].createdChannels[0].channel.binaryType).toBe('arraybuffer');

    // Early ICE candidate received BEFORE setRemoteDescription is buffered and flushed on acceptOffer.
    await handleSignalingMessage(
      p1,
      encodeSignalingMessage({
        version: SIGNALING_VERSION,
        kind: 'ice',
        fromPeerId: 0,
        toPeerId: 1,
        candidate: { candidate: 'candidate:early', sdpMid: '0', sdpMLineIndex: 0 },
      }),
    );
    expect(peer1Pcs[0].addedIceCandidates.length).toBe(0);

    const answer = await handleSignalingMessage(p1, encodeSignalingMessage(offer));
    expect(answer?.kind).toBe('answer');
    expect(peer1Pcs[0].addedIceCandidates.length).toBe(1);
    expect(peer1Pcs[0].addedIceCandidates[0].candidate).toBe('candidate:early');

    await handleSignalingMessage(p0, encodeSignalingMessage(answer!));
    expect(peer0Pcs[0].remoteDescription?.type).toBe('answer');

    // Simulate data channel delivery from initiator to responder.
    const ch0 = peer0Pcs[0].createdChannels[0].channel;
    const ch1 = new MockDataChannel(DEFAULT_DATA_CHANNEL_LABEL, DEFAULT_UNRELIABLE_CHANNEL_INIT);
    ch0.remote = ch1;
    ch1.remote = ch0;
    peer1Pcs[0].ondatachannel?.({ channel: ch1 });
    expect(ch1.binaryType).toBe('arraybuffer');

    ch0.open();
    ch1.open();
    expect(p0.getPeerState(1)).toBe('open');
    expect(p1.getPeerState(0)).toBe('open');
    expect(peer0States).toEqual([
      [1, 'connecting'],
      [1, 'open'],
    ]);

    // Send a subarray slice with non-zero byteOffset to confirm tight wire framing.
    const backing = new Uint8Array([0xff, 0x10, 0x20, 0x30, 0x40, 0xee]);
    const slice = backing.subarray(1, 5);
    p0.send(1, slice);
    const recv1 = p1.pollRecv();
    expect(recv1.length).toBe(1);
    expect(recv1[0][0]).toBe(0);
    expect(Array.from(recv1[0][1])).toEqual([0x10, 0x20, 0x30, 0x40]);
    expect(p1.pollRecv()).toEqual([]);

    // Bidirectional reply.
    p1.send(0, new Uint8Array([0xaa, 0xbb]));
    const recv0 = p0.pollRecv();
    expect(recv0.length).toBe(1);
    expect(recv0[0][0]).toBe(1);
    expect(Array.from(recv0[0][1])).toEqual([0xaa, 0xbb]);

    // Check RTT EWMA + getStats integration.
    expect(p0.estimatedRttMs(1)).toBe(0);
    peer0Pcs[0].statsEntries = [
      { type: 'candidate-pair', state: 'succeeded', nominated: true, currentRoundTripTime: 0.042 },
    ];
    await p0.refreshPeerStats(1);
    expect(p0.estimatedRttMs(1)).toBe(42);
    p0.recordRttSample(1, 92);
    expect(p0.estimatedRttMs(1)).toBe(52); // 0.8 * 42 + 0.2 * 92

    // Stats & clean shutdown via `bye` signaling.
    expect(p0.getStats()).toEqual({
      packetsSent: 1,
      packetsReceived: 1,
      bytesSent: 4,
      bytesReceived: 2,
      droppedQueueOverflow: 0,
      sendErrors: 0,
      peerCount: 1,
      openPeerCount: 1,
    });
    expect(peer0Signals.some((s) => s.kind === 'offer')).toBe(true);
    expect(peer1Signals.some((s) => s.kind === 'answer')).toBe(true);

    p0.closePeer(1, 'done');
    const byeMsg = peer0Signals.find((s) => s.kind === 'bye');
    expect(byeMsg).toBeDefined();
    await handleSignalingMessage(p1, byeMsg!);
    expect(p0.getPeerIds()).toEqual([]);
    expect(p1.getPeerIds()).toEqual([]);
    expect(peer0Pcs[0].closed).toBe(true);
    expect(ch0.closed).toBe(true);
  });

  test('enforces peer ID bounds, packet size cap, open-channel guard, and bounded recv queue', () => {
    const transport = new WebRtcTransport({
      localPeerId: 0,
      maxPacketBytes: 8,
      maxRecvQueue: 2,
      peerConnectionFactory: (cfg) => new MockPeerConnection(cfg),
    });

    const ch = new MockDataChannel(DEFAULT_DATA_CHANNEL_LABEL, DEFAULT_UNRELIABLE_CHANNEL_INIT);
    transport.attachDataChannel(2, ch);

    // Channel not open yet.
    expect(() => transport.send(2, new Uint8Array([1]))).toThrow(NetError);

    ch.open();
    // Packet exceeds maxPacketBytes.
    expect(() => transport.send(2, new Uint8Array(9))).toThrow(NetError);
    // Unknown peer.
    expect(() => transport.send(9, new Uint8Array([1]))).toThrow(NetError);
    // Invalid peer ID.
    expect(() => transport.send(256, new Uint8Array([1]))).toThrow(NetError);

    // Inbound queue drops oldest packet once maxRecvQueue is reached.
    ch.onmessage?.({ data: new Uint8Array([1]).buffer } as MessageEvent<unknown>);
    ch.onmessage?.({ data: new Uint8Array([2]).buffer } as MessageEvent<unknown>);
    ch.onmessage?.({ data: new Uint8Array([3]).buffer } as MessageEvent<unknown>);

    const drained = transport.pollRecv();
    expect(drained.map(([, b]) => b[0])).toEqual([2, 3]);
    expect(transport.getStats().droppedQueueOverflow).toBe(1);
    expect(transport.getStats().sendErrors).toBe(3);

    transport.closeAll();
    expect(transport.getPeerIds()).toEqual([]);
  });
});
