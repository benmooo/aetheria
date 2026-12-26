import {
  NetError,
  SIGNALING_VERSION,
  assertValidPeerId,
  type SignalingMessage,
} from './types';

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

export function validateSignalingObject(obj: unknown): SignalingMessage {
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

export function assertTargetIsLocal(msg: SignalingMessage, localPeerId: number): void {
  if (msg.toPeerId !== localPeerId) {
    throw new NetError(
      'ERR_SIGNALING_INVALID',
      `Signaling message addressed to peer ${msg.toPeerId}, expected localPeerId ${localPeerId}`,
      msg.toPeerId,
    );
  }
}
