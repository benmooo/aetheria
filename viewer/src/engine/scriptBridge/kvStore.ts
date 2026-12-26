/**
 * Bounded, deterministic script key-value store mirroring `crates/aetheria-script/src/kv_store.rs`.
 *
 * Uses UTF-8 byte-order key sorting and the exact `AKV1` binary framing so canonical
 * serialization matches Rust byte-for-byte across native and wasm32 targets.
 */

export const MAX_KV_ENTRIES = 256;
export const MAX_KV_KEY_BYTES = 64;
export const MAX_KV_VALUE_BYTES = 1024;
export const MAX_KV_TOTAL_BYTES = 65_536;

export const KV_CANONICAL_MAGIC = new Uint8Array([0x41, 0x4b, 0x56, 0x31]); // "AKV1"

const kvTextEncoder = new TextEncoder();
const kvTextDecoder = new TextDecoder('utf-8', { fatal: true });

export type ScriptKvErrorCode =
  | 'EmptyKey'
  | 'KeyTooLong'
  | 'ValueTooLarge'
  | 'EntryCapExceeded'
  | 'TotalBytesCapExceeded';

export interface ScriptKvErrorDetails {
  keyBytes?: number;
  valueBytes?: number;
  maxBytes?: number;
  maxEntries?: number;
  nextTotalBytes?: number;
  maxTotalBytes?: number;
}

export class ScriptKvError extends Error {
  readonly code: ScriptKvErrorCode;
  readonly keyBytes?: number;
  readonly valueBytes?: number;
  readonly maxBytes?: number;
  readonly maxEntries?: number;
  readonly nextTotalBytes?: number;
  readonly maxTotalBytes?: number;

  constructor(code: ScriptKvErrorCode, message: string, details: ScriptKvErrorDetails = {}) {
    super(message);
    this.name = 'ScriptKvError';
    this.code = code;
    Object.assign(this, details);
  }
}

function compareUtf8Bytes(a: Uint8Array, b: Uint8Array): number {
  const minLen = Math.min(a.byteLength, b.byteLength);
  for (let i = 0; i < minLen; i++) {
    if (a[i] !== b[i]) return a[i]! < b[i]! ? -1 : 1;
  }
  return a.byteLength === b.byteLength ? 0 : a.byteLength < b.byteLength ? -1 : 1;
}

interface StoredKvEntry {
  keyBytes: Uint8Array;
  value: Uint8Array;
}

/**
 * Deterministic, bounded key-value store matching Rust `aetheria_script::ScriptKvStore`.
 *
 * Tracks `total_bytes = sum(utf8_byte_length(key) + value.byteLength)` and atomically
 * rejects writes that violate any cap. Returned and stored byte arrays are copied so
 * callers cannot mutate internal state behind cap accounting.
 */
export class ScriptKvStore {
  private readonly entries = new Map<string, StoredKvEntry>();
  private totalBytesCount = 0;

  script_kv_get(key: string): Uint8Array | undefined {
    const entry = this.entries.get(key);
    return entry ? entry.value.slice() : undefined;
  }

  script_kv_set(key: string, value: Uint8Array): Uint8Array | undefined {
    if (key.length === 0) {
      throw new ScriptKvError('EmptyKey', 'script kv key must not be empty');
    }
    const keyBytes = kvTextEncoder.encode(key);
    if (keyBytes.byteLength > MAX_KV_KEY_BYTES) {
      throw new ScriptKvError(
        'KeyTooLong',
        `script kv key length ${keyBytes.byteLength} exceeds max ${MAX_KV_KEY_BYTES} bytes`,
        { keyBytes: keyBytes.byteLength, maxBytes: MAX_KV_KEY_BYTES },
      );
    }
    if (value.byteLength > MAX_KV_VALUE_BYTES) {
      throw new ScriptKvError(
        'ValueTooLarge',
        `script kv value length ${value.byteLength} exceeds max ${MAX_KV_VALUE_BYTES} bytes`,
        { valueBytes: value.byteLength, maxBytes: MAX_KV_VALUE_BYTES },
      );
    }

    const existing = this.entries.get(key);
    if (!existing && this.entries.size >= MAX_KV_ENTRIES) {
      throw new ScriptKvError(
        'EntryCapExceeded',
        `script kv entry count would exceed max ${MAX_KV_ENTRIES}`,
        { maxEntries: MAX_KV_ENTRIES },
      );
    }

    const nextTotalBytes = existing
      ? this.totalBytesCount - existing.value.byteLength + value.byteLength
      : this.totalBytesCount + keyBytes.byteLength + value.byteLength;

    if (nextTotalBytes > MAX_KV_TOTAL_BYTES) {
      throw new ScriptKvError(
        'TotalBytesCapExceeded',
        `script kv total bytes ${nextTotalBytes} exceeds max ${MAX_KV_TOTAL_BYTES}`,
        { nextTotalBytes, maxTotalBytes: MAX_KV_TOTAL_BYTES },
      );
    }

    const previous = existing ? existing.value.slice() : undefined;
    this.entries.set(key, { keyBytes, value: value.slice() });
    this.totalBytesCount = nextTotalBytes;
    return previous;
  }

  script_kv_remove(key: string): Uint8Array | undefined {
    const existing = this.entries.get(key);
    if (!existing) {
      return undefined;
    }
    this.entries.delete(key);
    this.totalBytesCount -= existing.keyBytes.byteLength + existing.value.byteLength;
    return existing.value.slice();
  }

  len(): number {
    return this.entries.size;
  }

  is_empty(): boolean {
    return this.entries.size === 0;
  }

  total_bytes(): number {
    return this.totalBytesCount;
  }

  keys(): string[] {
    return this.sortedEntries().map(([key]) => key);
  }

  clear(): void {
    this.entries.clear();
    this.totalBytesCount = 0;
  }

  /** Encodes entries in the canonical `AKV1` binary format matching Rust `canonical_bytes()`. */
  toCanonicalBytes(): Uint8Array {
    const sorted = this.sortedEntries();
    const totalLen = KV_CANONICAL_MAGIC.byteLength + 4 + sorted.length * 8 + this.totalBytesCount;
    const out = new Uint8Array(totalLen);
    const view = new DataView(out.buffer);
    out.set(KV_CANONICAL_MAGIC, 0);
    let offset = KV_CANONICAL_MAGIC.byteLength;
    view.setUint32(offset, sorted.length, true);
    offset += 4;
    for (const [, entry] of sorted) {
      view.setUint32(offset, entry.keyBytes.byteLength, true);
      offset += 4;
      out.set(entry.keyBytes, offset);
      offset += entry.keyBytes.byteLength;
      view.setUint32(offset, entry.value.byteLength, true);
      offset += 4;
      out.set(entry.value, offset);
      offset += entry.value.byteLength;
    }
    return out;
  }

  /** Decodes a canonical `AKV1` byte buffer, enforcing all store caps. */
  static fromCanonicalBytes(bytes: Uint8Array): ScriptKvStore {
    if (bytes.byteLength < KV_CANONICAL_MAGIC.byteLength + 4) {
      throw new Error('invalid AKV1 payload: truncated header');
    }
    for (let i = 0; i < KV_CANONICAL_MAGIC.byteLength; i++) {
      if (bytes[i] !== KV_CANONICAL_MAGIC[i]) throw new Error('invalid AKV1 payload: bad magic');
    }
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let offset = KV_CANONICAL_MAGIC.byteLength;
    const count = view.getUint32(offset, true);
    offset += 4;
    if (count > MAX_KV_ENTRIES) {
      throw new ScriptKvError(
        'EntryCapExceeded',
        `script kv entry count ${count} exceeds max ${MAX_KV_ENTRIES}`,
        { maxEntries: MAX_KV_ENTRIES },
      );
    }

    const store = new ScriptKvStore();
    for (let i = 0; i < count; i++) {
      if (offset + 4 > bytes.byteLength) {
        throw new Error('invalid AKV1 payload: truncated key length');
      }
      const keyLen = view.getUint32(offset, true);
      offset += 4;
      if (offset + keyLen + 4 > bytes.byteLength) {
        throw new Error('invalid AKV1 payload: truncated key bytes');
      }
      const key = kvTextDecoder.decode(bytes.subarray(offset, offset + keyLen));
      offset += keyLen;
      const valLen = view.getUint32(offset, true);
      offset += 4;
      if (offset + valLen > bytes.byteLength) {
        throw new Error('invalid AKV1 payload: truncated value bytes');
      }
      const val = bytes.subarray(offset, offset + valLen);
      offset += valLen;
      store.script_kv_set(key, val);
    }
    if (offset !== bytes.byteLength) {
      throw new Error('invalid AKV1 payload: trailing bytes');
    }
    return store;
  }

  /** Serializes to canonical sorted-key JSON with byte arrays encoded as number arrays. */
  toCanonicalJson(): string {
    const entriesObj: Record<string, number[]> = {};
    for (const [key, entry] of this.sortedEntries()) {
      entriesObj[key] = Array.from(entry.value);
    }
    return JSON.stringify({ entries: entriesObj });
  }

  private sortedEntries(): Array<[string, StoredKvEntry]> {
    return Array.from(this.entries.entries()).sort((a, b) =>
      compareUtf8Bytes(a[1].keyBytes, b[1].keyBytes),
    );
  }
}
