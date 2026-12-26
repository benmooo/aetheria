import { describe, expect, test } from 'bun:test';

import {
  KV_CANONICAL_MAGIC,
  MAX_KV_ENTRIES,
  MAX_KV_KEY_BYTES,
  MAX_KV_TOTAL_BYTES,
  MAX_KV_VALUE_BYTES,
  ScriptKvError,
  ScriptKvStore,
} from '../scriptBridge/kvStore';
import { ScriptKvStore as ReexportedKvStore } from '../scriptBridge/types';

function expectKvErrorCode(fn: () => unknown, expectedCode: ScriptKvError['code']): void {
  let caught: unknown;
  try {
    fn();
  } catch (err) {
    caught = err;
  }
  expect(caught).toBeInstanceOf(ScriptKvError);
  expect((caught as ScriptKvError).code).toBe(expectedCode);
}

describe('ScriptKvStore (xtarget3.script_kv_store)', () => {
  test('re-exports cleanly from scriptBridge/types', () => {
    expect(ReexportedKvStore).toBe(ScriptKvStore);
  });

  test('supports CRUD, defensive copies, sorted keys, and byte accounting', () => {
    const store = new ScriptKvStore();
    expect(store.is_empty()).toBe(true);
    expect(store.len()).toBe(0);
    expect(store.total_bytes()).toBe(0);
    expect(store.script_kv_get('missing')).toBeUndefined();
    expect(store.script_kv_remove('missing')).toBeUndefined();

    const input = new Uint8Array([1, 2, 3]);
    expect(store.script_kv_set('beta', input)).toBeUndefined();
    input[0] = 99; // Mutating caller buffer must not affect stored value.
    expect(store.script_kv_get('beta')).toEqual(new Uint8Array([1, 2, 3]));

    const fetched = store.script_kv_get('beta')!;
    fetched[1] = 88; // Mutating returned buffer must not affect stored value.
    expect(store.script_kv_get('beta')).toEqual(new Uint8Array([1, 2, 3]));

    expect(store.script_kv_set('alpha', new Uint8Array([9]))).toBeUndefined();
    expect(store.len()).toBe(2);
    expect(store.is_empty()).toBe(false);
    // "beta"(4)+3 + "alpha"(5)+1 = 13
    expect(store.total_bytes()).toBe(13);
    expect(store.keys()).toEqual(['alpha', 'beta']);

    const prev = store.script_kv_set('beta', new Uint8Array([4, 5]));
    expect(prev).toEqual(new Uint8Array([1, 2, 3]));
    expect(store.total_bytes()).toBe(12);

    const removed = store.script_kv_remove('alpha');
    expect(removed).toEqual(new Uint8Array([9]));
    expect(store.total_bytes()).toBe(6);
    expect(store.len()).toBe(1);

    store.clear();
    expect(store.is_empty()).toBe(true);
    expect(store.total_bytes()).toBe(0);
  });

  test('enforces key and value caps atomically', () => {
    const store = new ScriptKvStore();
    expectKvErrorCode(() => store.script_kv_set('', new Uint8Array([1])), 'EmptyKey');

    const maxKey = 'k'.repeat(MAX_KV_KEY_BYTES);
    expect(store.script_kv_set(maxKey, new Uint8Array([1]))).toBeUndefined();
    expectKvErrorCode(
      () => store.script_kv_set('k'.repeat(MAX_KV_KEY_BYTES + 1), new Uint8Array([1])),
      'KeyTooLong',
    );

    const maxVal = new Uint8Array(MAX_KV_VALUE_BYTES).fill(0xab);
    expect(store.script_kv_set('v', maxVal)).toBeUndefined();
    expectKvErrorCode(
      () => store.script_kv_set('v', new Uint8Array(MAX_KV_VALUE_BYTES + 1).fill(0xcd)),
      'ValueTooLarge',
    );
    expect(store.script_kv_get('v')?.byteLength).toBe(MAX_KV_VALUE_BYTES);
  });

  test('enforces entry cap and total bytes cap', () => {
    const entryStore = new ScriptKvStore();
    for (let i = 0; i < MAX_KV_ENTRIES; i++) {
      entryStore.script_kv_set(`k${String(i).padStart(3, '0')}`, new Uint8Array([i & 0xff]));
    }
    expect(entryStore.len()).toBe(MAX_KV_ENTRIES);
    expectKvErrorCode(
      () => entryStore.script_kv_set('overflow', new Uint8Array([0])),
      'EntryCapExceeded',
    );
    expect(entryStore.script_kv_set('k000', new Uint8Array([42]))).toEqual(new Uint8Array([0]));

    const byteStore = new ScriptKvStore();
    let idx = 0;
    while (byteStore.total_bytes() < MAX_KV_TOTAL_BYTES) {
      const key = `b${String(idx).padStart(3, '0')}`;
      const remaining = MAX_KV_TOTAL_BYTES - byteStore.total_bytes();
      if (remaining <= key.length) break;
      const valLen = Math.min(remaining - key.length, MAX_KV_VALUE_BYTES);
      byteStore.script_kv_set(key, new Uint8Array(valLen).fill(idx & 0xff));
      idx++;
    }
    expect(byteStore.total_bytes()).toBe(MAX_KV_TOTAL_BYTES);
    expectKvErrorCode(
      () => byteStore.script_kv_set('extra', new Uint8Array([1])),
      'TotalBytesCapExceeded',
    );
    expect(byteStore.total_bytes()).toBe(MAX_KV_TOTAL_BYTES);
  });

  test('matches Rust AKV1 canonical binary test vector and round-trips', () => {
    const store = new ScriptKvStore();
    store.script_kv_set('score', new Uint8Array([0x00, 0x2a]));
    store.script_kv_set('flag', new Uint8Array([1]));

    const bytes = store.toCanonicalBytes();
    expect(bytes.subarray(0, 4)).toEqual(KV_CANONICAL_MAGIC);
    const expected = new Uint8Array([
      0x41, 0x4b, 0x56, 0x31, // "AKV1"
      2, 0, 0, 0, // count = 2
      4, 0, 0, 0, 0x66, 0x6c, 0x61, 0x67, 1, 0, 0, 0, 1, // "flag" -> [1]
      5, 0, 0, 0, 0x73, 0x63, 0x6f, 0x72, 0x65, 2, 0, 0, 0, 0x00, 0x2a, // "score" -> [0, 42]
    ]);
    expect(bytes).toEqual(expected);

    const decoded = ScriptKvStore.fromCanonicalBytes(bytes);
    expect(decoded.total_bytes()).toBe(store.total_bytes());
    expect(decoded.keys()).toEqual(['flag', 'score']);
    expect(decoded.script_kv_get('score')).toEqual(new Uint8Array([0x00, 0x2a]));
    expect(decoded.toCanonicalJson()).toBe('{"entries":{"flag":[1],"score":[0,42]}}');

    // Insertion order independence.
    const reverse = new ScriptKvStore();
    reverse.script_kv_set('flag', new Uint8Array([1]));
    reverse.script_kv_set('score', new Uint8Array([0x00, 0x2a]));
    expect(reverse.toCanonicalBytes()).toEqual(bytes);
  });

  test('orders keys by UTF-8 bytes matching Rust BTreeMap', () => {
    const store = new ScriptKvStore();
    // U+E000 (BMP, UTF-16 0xE000, UTF-8 EE 80 80) vs U+1F600 (UTF-16 D83D DE00, UTF-8 F0 9F 98 80)
    // In UTF-16 order U+1F600 < U+E000; in UTF-8 / Unicode code point order U+E000 < U+1F600.
    store.script_kv_set('😀', new Uint8Array([1]));
    store.script_kv_set('\uE000', new Uint8Array([2]));
    expect(store.keys()).toEqual(['\uE000', '😀']);
  });
});
