import {
  ENTITY_ID_INVALID,
  ScriptHostError,
  type QueuedScriptIntent,
  type ScriptEntityId,
  type ScriptIntent,
  type ScriptTickOutput,
} from './types';

const f32Buf = new ArrayBuffer(4);
const f32View = new DataView(f32Buf);
export const textEncoder = new TextEncoder();
export const textDecoder = new TextDecoder('utf-8', { fatal: true });

/** Returns the IEEE-754 `f32` bit pattern as `0x`-prefixed 8-hex-digit string. */
export function f32ToBitsHex(value: number): string {
  f32View.setFloat32(0, Math.fround(value), true);
  const bits = f32View.getUint32(0, true) >>> 0;
  return `0x${bits.toString(16).padStart(8, '0')}`;
}

/**
 * Validates that `value` is a finite IEEE-754 `f32` and normalizes `-0.0` to `+0.0`.
 * Throws [`ScriptHostError`] with code `script_invalid_float` on `NaN` or `±Infinity`.
 */
export function canonicalizeF32(value: number, field = 'value'): number {
  const f = Math.fround(value);
  if (!Number.isFinite(f)) {
    const bitsHex = f32ToBitsHex(f);
    throw new ScriptHostError(
      'script_invalid_float',
      `script_invalid_float: non-finite float in \`${field}\` (bits ${bitsHex})`,
      { field, valueBits: bitsHex },
    );
  }
  return f === 0 ? 0 : f;
}

/** Returns exact UTF-8 byte length of a string. */
export function utf8ByteLength(text: string): number {
  return textEncoder.encode(text).byteLength;
}

/** Recursively sorts object keys lexicographically and normalizes `-0` to `+0`. */
export function canonicalizeJsonValue(value: unknown): unknown {
  if (typeof value === 'number') {
    return value === 0 ? 0 : value;
  }
  if (Array.isArray(value)) {
    return value.map(canonicalizeJsonValue);
  }
  if (value !== null && typeof value === 'object') {
    const sorted: Record<string, unknown> = {};
    const keys = Object.keys(value as Record<string, unknown>).sort();
    for (const k of keys) {
      sorted[k] = canonicalizeJsonValue((value as Record<string, unknown>)[k]);
    }
    return sorted;
  }
  return value;
}

/** Canonical unsigned lexicographical ordering matching `aetheria_ecs::EntityId`. */
export function compareEntityIds(a: ScriptEntityId, b: ScriptEntityId): number {
  const ai = a.index >>> 0;
  const bi = b.index >>> 0;
  if (ai !== bi) {
    return ai < bi ? -1 : 1;
  }
  const ag = a.gen >>> 0;
  const bg = b.gen >>> 0;
  if (ag !== bg) {
    return ag < bg ? -1 : 1;
  }
  return 0;
}

/** Returns a copy sorted by `(script_priority, invocation_order, entity_id.index, entity_id.gen)`. */
export function sortCanonicalIntents(intents: readonly QueuedScriptIntent[]): QueuedScriptIntent[] {
  return [...intents].sort((a, b) => {
    if (a.script_priority !== b.script_priority) {
      return a.script_priority < b.script_priority ? -1 : 1;
    }
    const ao = a.invocation_order >>> 0;
    const bo = b.invocation_order >>> 0;
    if (ao !== bo) {
      return ao < bo ? -1 : 1;
    }
    return compareEntityIds(a.entity_id, b.entity_id);
  });
}

/** Merges and canonically sorts intents across multiple module tick outputs. */
export function mergeAndSortScriptOutputs(
  outputs: readonly ScriptTickOutput[],
): QueuedScriptIntent[] {
  const merged: QueuedScriptIntent[] = [];
  for (const out of outputs) {
    if (out.ok) {
      merged.push(...out.queued_intents);
    }
  }
  return sortCanonicalIntents(merged);
}

export function targetEntityOf(intent: ScriptIntent): ScriptEntityId {
  switch (intent.kind) {
    case 'ApplyImpulse':
    case 'Despawn':
    case 'PatchComponentJson':
      return intent.entity;
    case 'SpawnPrefab':
    case 'RequestLevelTransition':
    case 'EmitEvent':
    case 'EmitCueAt':
    case 'EmitUiSignal':
      return ENTITY_ID_INVALID;
  }
}

export function ruleIdForError(err: ScriptHostError): string {
  switch (err.code) {
    case 'script_fuel_exhausted':
      return 'script_fuel_exhausted';
    case 'script_invalid_float':
      return 'script_invalid_float';
    default:
      return 'script_trapped';
  }
}
