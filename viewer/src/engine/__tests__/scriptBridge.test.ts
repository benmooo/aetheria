import { describe, expect, test } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import {
  DEFAULT_MAX_EVENT_BYTES,
  DEFAULT_MAX_QUERY_RESULTS,
  ENTITY_ID_INVALID,
  HOST_MODULE_NAME,
  ScriptHostError,
  ScriptHostSession,
  WIT_PACKAGE,
  canonicalizeF32,
  mergeAndSortScriptOutputs,
  parseScriptCapability,
  runScriptModuleWithHost,
  sortCanonicalIntents,
  type ScriptWorldView,
} from '../scriptBridge';
import { AetheriaWasmClient } from '../wasmClient';

const RELEASE_WASM_PATH = resolve(
  import.meta.dir,
  '../../../../target/wasm32-unknown-unknown/release/aetheria_wasm.wasm',
);

// ---------------------------------------------------------------------------
// Minimal hand-encoded WebAssembly binary encoder for dependency-free tests.
// ---------------------------------------------------------------------------

function uleb128(value: number): number[] {
  const out: number[] = [];
  let v = value >>> 0;
  do {
    let byte = v & 0x7f;
    v >>>= 7;
    if (v !== 0) byte |= 0x80;
    out.push(byte);
  } while (v !== 0);
  return out;
}

function sleb128(value: number): number[] {
  const out: number[] = [];
  let v = value | 0;
  let more = true;
  while (more) {
    let byte = v & 0x7f;
    v >>= 7;
    const signBit = (byte & 0x40) !== 0;
    if ((v === 0 && !signBit) || (v === -1 && signBit)) {
      more = false;
    } else {
      byte |= 0x80;
    }
    out.push(byte);
  }
  return out;
}

function f32Bytes(value: number): number[] {
  const buf = new ArrayBuffer(4);
  new DataView(buf).setFloat32(0, value, true);
  return [...new Uint8Array(buf)];
}

function encodeString(str: string): number[] {
  const bytes = [...new TextEncoder().encode(str)];
  return [...uleb128(bytes.length), ...bytes];
}

function section(id: number, payload: number[]): number[] {
  return [id, ...uleb128(payload.length), ...payload];
}

function funcType(params: number[], results: number[]): number[] {
  return [0x60, ...uleb128(params.length), ...params, ...uleb128(results.length), ...results];
}

const I32 = 0x7f;
const I64 = 0x7e;
const F32 = 0x7d;

function encodeWasmModule(opts: {
  types: number[][];
  imports?: Array<{ module: string; name: string; typeIdx: number }>;
  funcs?: Array<{ typeIdx: number; body: number[] }>;
  exports?: Array<{ name: string; kind: number; index: number }>;
  memoryPages?: number;
  data?: Array<{ offset: number; bytes: number[] }>;
}): Uint8Array {
  const imports = opts.imports ?? [];
  const funcs = opts.funcs ?? [];
  const exports = opts.exports ?? [];
  const out: number[] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

  out.push(...section(1, [...uleb128(opts.types.length), ...opts.types.flat()]));

  if (imports.length > 0) {
    const body = [...uleb128(imports.length)];
    for (const imp of imports) {
      body.push(...encodeString(imp.module), ...encodeString(imp.name), 0x00, ...uleb128(imp.typeIdx));
    }
    out.push(...section(2, body));
  }

  if (funcs.length > 0) {
    out.push(...section(3, [...uleb128(funcs.length), ...funcs.map((f) => f.typeIdx)]));
  }

  if (opts.memoryPages !== undefined) {
    out.push(...section(5, [1, 0x00, ...uleb128(opts.memoryPages)]));
  }

  if (exports.length > 0) {
    const body = [...uleb128(exports.length)];
    for (const exp of exports) {
      body.push(...encodeString(exp.name), exp.kind, ...uleb128(exp.index));
    }
    out.push(...section(7, body));
  }

  if (funcs.length > 0) {
    const body = [...uleb128(funcs.length)];
    for (const f of funcs) {
      const code = [0x00, ...f.body, 0x0b];
      body.push(...uleb128(code.length), ...code);
    }
    out.push(...section(10, body));
  }

  if (opts.data && opts.data.length > 0) {
    const body = [...uleb128(opts.data.length)];
    for (const seg of opts.data) {
      body.push(0x00, 0x41, ...sleb128(seg.offset), 0x0b, ...uleb128(seg.bytes.length), ...seg.bytes);
    }
    out.push(...section(11, body));
  }

  return new Uint8Array(out);
}

/** Module importing `apply_impulse(i32, i32, f32, f32) -> i32` and calling it with `(idx, gen, dx, dy)`. */
function buildImpulseWasm(idx: number, gen: number, dx: number, dy: number, repeat = 1): Uint8Array {
  const body: number[] = [];
  for (let i = 0; i < repeat; i++) {
    body.push(
      0x41, ...sleb128(idx + i),
      0x41, ...sleb128(gen),
      0x43, ...f32Bytes(dx),
      0x43, ...f32Bytes(dy),
      0x10, 0x00, // call import 0 (apply_impulse)
      0x1a, // drop
    );
  }
  body.push(0x41, 0x00); // return 0
  return encodeWasmModule({
    types: [
      funcType([I32, I32, F32, F32], [I32]),
      funcType([I64, I32], [I32]),
    ],
    imports: [{ module: HOST_MODULE_NAME, name: 'apply_impulse', typeIdx: 0 }],
    funcs: [{ typeIdx: 1, body }],
    exports: [{ name: 'on_tick', kind: 0x00, index: 1 }],
  });
}

/** Module that reads RNG, emits event, spawns prefab, and applies impulse with -0.0. */
function buildMultiHostCallWasm(eventKind: string, eventPayload: string, prefab: string): Uint8Array {
  const enc = new TextEncoder();
  const kindBytes = [...enc.encode(eventKind)];
  const payloadBytes = [...enc.encode(eventPayload)];
  const prefabBytes = [...enc.encode(prefab)];
  const kindPtr = 0;
  const payloadPtr = 64;
  const prefabPtr = 256;

  return encodeWasmModule({
    types: [
      funcType([I32], [I32]), // rng_next_u32
      funcType([I32, I32, I32, I32], [I32]), // emit_event
      funcType([I32, I32, F32, F32], [I32]), // spawn_prefab / apply_impulse
      funcType([I64, I32], [I32]), // on_tick
    ],
    imports: [
      { module: HOST_MODULE_NAME, name: 'rng_next_u32', typeIdx: 0 },
      { module: HOST_MODULE_NAME, name: 'emit_event', typeIdx: 1 },
      { module: HOST_MODULE_NAME, name: 'spawn_prefab', typeIdx: 2 },
      { module: HOST_MODULE_NAME, name: 'apply_impulse', typeIdx: 2 },
    ],
    funcs: [
      {
        typeIdx: 3,
        body: [
          // call rng_next_u32(7)
          0x41, ...sleb128(7),
          0x10, 0x00,
          0x1a,
          // call emit_event(kindPtr, kindLen, payloadPtr, payloadLen)
          0x41, ...sleb128(kindPtr),
          0x41, ...sleb128(kindBytes.length),
          0x41, ...sleb128(payloadPtr),
          0x41, ...sleb128(payloadBytes.length),
          0x10, 0x01,
          0x1a,
          // call spawn_prefab(prefabPtr, prefabLen, -0.0, 12.5)
          0x41, ...sleb128(prefabPtr),
          0x41, ...sleb128(prefabBytes.length),
          0x43, ...f32Bytes(-0.0),
          0x43, ...f32Bytes(12.5),
          0x10, 0x02,
          0x1a,
          // call apply_impulse(3, 1, -0.0, 4.0)
          0x41, ...sleb128(3),
          0x41, ...sleb128(1),
          0x43, ...f32Bytes(-0.0),
          0x43, ...f32Bytes(4.0),
          0x10, 0x03,
          0x1a,
          0x41, 0x00,
        ],
      },
    ],
    memoryPages: 1,
    exports: [
      { name: 'memory', kind: 0x02, index: 0 },
      { name: 'on_tick', kind: 0x00, index: 4 },
    ],
    data: [
      { offset: kindPtr, bytes: kindBytes },
      { offset: payloadPtr, bytes: payloadBytes },
      { offset: prefabPtr, bytes: prefabBytes },
    ],
  });
}

function makeWorld(count = 200): ScriptWorldView {
  const entities = Array.from({ length: count }, (_, i) => ({
    index: count - 1 - i, // intentionally unsorted to prove host sorting
    gen: 1,
  }));
  return {
    get_pos: (id) => ({ x: -0.0, y: id.index * 2 }),
    get_hp_bp: (id) => (id.index === 1 ? 1000 : null),
    get_input: (pid) =>
      pid === 0
        ? { player_id: 0, move_x: 1, move_y: 0, aim_x: 100, aim_y: -50, action_bits: 3 }
        : null,
    get_component_json: (_id, comp) => (comp === 'combat.health' ? '{"hp_bp":1000}' : null),
    query_radius: (_c, _r, _tag, max) => entities.slice(0, max),
    query_aabb: (_b, _tag, max) => entities.slice(0, max),
    query_tag: (_tag, max) => entities.slice(0, max),
    component_schema: (comp) => {
      if (comp === 'combat.health') return { read_only: false, allowed_keys: ['hp_bp', 'max_hp_bp'] };
      if (comp === 'core.id') return { read_only: true };
      return null;
    },
    rng_next_u32: (stream) => (stream * 1103515245 + 12345) >>> 0,
  };
}

describe('scriptBridge (aetheria:sim@0.2.0 WebAssembly.Instance host)', () => {
  test('executes a real hand-encoded WASM module through the host bridge with -0.0 canonicalization', () => {
    const wasm = buildMultiHostCallWasm('jump', '{"height":3}', 'coin');
    const out = runScriptModuleWithHost({
      module: wasm,
      meta: {
        module_id: 'plat_helper',
        fuel_per_tick: 100,
        script_priority: 5,
        capabilities: ['rng', 'emit_event', 'spawn', 'apply_impulse'],
      },
      world: makeWorld(),
      tick: 42,
      dtTicks: 1,
    });

    expect(out.ok).toBe(true);
    expect(out.violations).toEqual([]);
    expect(out.fuel_consumed).toBe(1 + 2 + 4 + 2);
    expect(out.intents.length).toBe(3);

    expect(out.intents[0]).toEqual({ kind: 'EmitEvent', event_kind: 'jump', payload_json: '{"height":3}' });
    const spawn = out.intents[1];
    expect(spawn.kind).toBe('SpawnPrefab');
    if (spawn.kind === 'SpawnPrefab') {
      expect(Object.is(spawn.pos.x, 0)).toBe(true);
      expect(Object.is(spawn.pos.x, -0)).toBe(false);
      expect(spawn.pos.y).toBe(12.5);
    }
    const imp = out.intents[2];
    expect(imp.kind).toBe('ApplyImpulse');
    if (imp.kind === 'ApplyImpulse') {
      expect(Object.is(imp.dx, 0)).toBe(true);
      expect(Object.is(imp.dx, -0)).toBe(false);
      expect(imp.dy).toBe(4.0);
    }
    // Non-entity intents use EntityId::INVALID (u32::MAX, 0).
    expect(out.queued_intents[0].entity_id).toEqual(ENTITY_ID_INVALID);
  });

  test('denies unauthorized capability with ERR_CAPABILITY_DENIED and discards queued intents', () => {
    const wasm = buildMultiHostCallWasm('evt', '{}', 'coin');
    const out = runScriptModuleWithHost({
      module: wasm,
      meta: {
        module_id: 'restricted',
        fuel_per_tick: 100,
        capabilities: ['rng', 'emit_event'], // missing spawn_prefab / apply_impulse
      },
      world: makeWorld(),
      tick: 1,
    });

    expect(out.ok).toBe(false);
    expect(out.error?.code).toBe('ERR_CAPABILITY_DENIED');
    expect(out.error?.capability).toBe('spawn_prefab');
    expect(out.intents).toEqual([]);
    expect(out.queued_intents).toEqual([]);
  });

  test('rejects NaN, +Infinity, and -Infinity with script_invalid_float and normalizes -0.0', () => {
    expect(Object.is(canonicalizeF32(-0.0, 'dx'), 0)).toBe(true);

    for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      const wasm = buildImpulseWasm(1, 1, bad, 1.0);
      const out = runScriptModuleWithHost({
        module: wasm,
        meta: { module_id: 'bad_float', fuel_per_tick: 100, capabilities: ['apply_impulse'] },
        world: makeWorld(),
        tick: 7,
      });
      expect(out.ok).toBe(false);
      expect(out.error?.code).toBe('script_invalid_float');
      expect(out.violations.some((v) => v.rule_id === 'script_invalid_float')).toBe(true);
      expect(out.intents).toEqual([]);
    }
  });

  test('enforces max_results <= 128, payload <= 4096 bytes, and per-tick emission caps', () => {
    const session = new ScriptHostSession(
      {
        module_id: 'caps_test',
        fuel_per_tick: 1000,
        capabilities: ['read_world', 'emit_event', 'cues', 'ui_signals', 'mutate_world'],
      },
      makeWorld(250),
      3,
      {
        max_query_results: 999, // clamped to 128
        max_events_per_tick: 2,
        max_cues_per_tick: 1,
        max_ui_signals_per_tick: 1,
        max_patches_per_tick: 1,
      },
    );

    const ids = session.query_tag('enemy', 500);
    expect(ids.length).toBe(DEFAULT_MAX_QUERY_RESULTS);
    // Results must be sorted in ascending EntityId order even though world returned reverse.
    expect(ids[0].index).toBeLessThan(ids[1].index);

    const huge = JSON.stringify({ data: 'x'.repeat(DEFAULT_MAX_EVENT_BYTES) });
    expect(() => session.emit_event('too_big', huge)).toThrow(ScriptHostError);
    try {
      session.emit_event('too_big', huge);
    } catch (e) {
      expect((e as ScriptHostError).code).toBe('ERR_PAYLOAD_TOO_LARGE');
    }

    session.emit_event('ok1', '{"a":1}');
    session.emit_event('ok2', '{"a":2}');
    expect(() => session.emit_event('ok3', '{"a":3}')).toThrow(/ERR_EVENT_CAP_EXCEEDED/);

    session.emit_cue('sfx_jump', { x: -0.0, y: 2 }, 0.5);
    expect(() => session.emit_cue('sfx_land', { x: 0, y: 0 }, 0.5)).toThrow(/ERR_CUE_CAP_EXCEEDED/);

    session.emit_ui_signal('hp', '{"b":2,"a":1}');
    expect(() => session.emit_ui_signal('mp', '{}')).toThrow(/ERR_UI_SIGNAL_CAP_EXCEEDED/);

    session.patch_component_json({ index: 1, gen: 1 }, 'combat.health', '{"hp_bp":900}');
    expect(() =>
      session.patch_component_json({ index: 1, gen: 1 }, 'combat.health', '{"hp_bp":800}'),
    ).toThrow(/ERR_PATCH_CAP_EXCEEDED/);

    expect(() =>
      session.patch_component_json({ index: 1, gen: 1 }, 'core.id', '{"id":1}'),
    ).toThrow(ScriptHostError);
  });

  test('meters fuel budget and aborts with script_fuel_exhausted', () => {
    // 5 apply_impulse calls * 2 fuel = 10 fuel required; budget = 6.
    const wasm = buildImpulseWasm(1, 1, 1.0, 2.0, 5);
    const out = runScriptModuleWithHost({
      module: wasm,
      meta: { module_id: 'hungry', fuel_per_tick: 6, capabilities: ['apply_impulse'] },
      world: makeWorld(),
      tick: 9,
    });

    expect(out.ok).toBe(false);
    expect(out.error?.code).toBe('script_fuel_exhausted');
    expect(out.fuel_consumed).toBe(8);
    expect(out.violations.some((v) => v.rule_id === 'script_fuel_exhausted')).toBe(true);
    expect(out.intents).toEqual([]);
  });

  test('sorts intents canonically by (script_priority, invocation_order, entity_id.index, entity_id.gen)', () => {
    const unsorted = [
      {
        script_priority: 10,
        invocation_order: 0,
        entity_id: { index: 1, gen: 1 },
        intent: { kind: 'Despawn' as const, entity: { index: 1, gen: 1 } },
      },
      {
        script_priority: 0,
        invocation_order: 1,
        entity_id: { index: 5, gen: 2 },
        intent: { kind: 'Despawn' as const, entity: { index: 5, gen: 2 } },
      },
      {
        script_priority: 0,
        invocation_order: 1,
        entity_id: { index: 5, gen: 1 },
        intent: { kind: 'Despawn' as const, entity: { index: 5, gen: 1 } },
      },
      {
        script_priority: 0,
        invocation_order: 1,
        entity_id: { index: 2, gen: 9 },
        intent: { kind: 'Despawn' as const, entity: { index: 2, gen: 9 } },
      },
      {
        script_priority: 0,
        invocation_order: 0,
        entity_id: { index: 99, gen: 1 },
        intent: { kind: 'Despawn' as const, entity: { index: 99, gen: 1 } },
      },
    ];
    const sorted = sortCanonicalIntents(unsorted);
    expect(
      sorted.map((q) => [q.script_priority, q.invocation_order, q.entity_id.index, q.entity_id.gen]),
    ).toEqual([
      [0, 0, 99, 1],
      [0, 1, 2, 9],
      [0, 1, 5, 1],
      [0, 1, 5, 2],
      [10, 0, 1, 1],
    ]);

    const high = runScriptModuleWithHost({
      module: buildImpulseWasm(2, 1, 1, 0),
      meta: { module_id: 'high', script_priority: 1, fuel_per_tick: 50, capabilities: ['apply_impulse'] },
      world: makeWorld(),
      tick: 1,
    });
    const low = runScriptModuleWithHost({
      module: buildImpulseWasm(1, 1, 2, 0),
      meta: { module_id: 'low', script_priority: -5, fuel_per_tick: 50, capabilities: ['apply_impulse'] },
      world: makeWorld(),
      tick: 1,
    });
    const merged = mergeAndSortScriptOutputs([high, low]);
    expect(merged.map((q) => q.script_priority)).toEqual([-5, 1]);
  });

  test('supports ADR-0010 capability aliases', () => {
    expect(parseScriptCapability('spawn')).toBe('spawn_prefab');
    expect(parseScriptCapability('cues')).toBe('emit_cue');
    expect(parseScriptCapability('ui_signals')).toBe('emit_ui_signal');
    expect(parseScriptCapability('nonexistent')).toBeNull();
  });

  test('achieves deterministic parity with Rust WASM ABI validator exports', async () => {
    if (!existsSync(RELEASE_WASM_PATH)) {
      return;
    }
    const client = await AetheriaWasmClient.loadFromBytes(readFileSync(RELEASE_WASM_PATH));

    const caps = client.getScriptCapabilities();
    expect(caps.wit_package).toBe(WIT_PACKAGE);
    expect(caps.host_module).toBe(HOST_MODULE_NAME);
    expect(caps.limits.max_query_results).toBe(DEFAULT_MAX_QUERY_RESULTS);
    expect(caps.limits.max_event_bytes).toBe(DEFAULT_MAX_EVENT_BYTES);
    expect(caps.capabilities).toContain('spawn_prefab');
    expect(caps.aliases.spawn).toBe('spawn_prefab');

    // Valid batch: verify canonical ordering and -0.0 -> +0.0 + max_results clamping match TS.
    const validReport = client.validateScriptIntentJson({
      capabilities: ['read_world', 'apply_impulse', 'spawn', 'cues', 'ui_signals'],
      max_query_results: 500,
      intents: [
        {
          kind: 'apply_impulse',
          script_priority: 5,
          invocation_order: 0,
          entity_id: { index: 1, gen: 1 },
          floats: { dx: -0.0, dy: 2.5 },
        },
        {
          kind: 'query_tag',
          script_priority: -1,
          invocation_order: 0,
          max_results: 250,
        },
        {
          kind: 'emit_cue',
          script_priority: 0,
          invocation_order: 0,
          floats: { x: 4, y: -0.0, intensity: 1 },
        },
        {
          kind: 'emit_ui_signal',
          script_priority: 0,
          invocation_order: 0,
          payload_json: '{"z":1,"a":2}',
        },
      ],
    });
    expect(validReport.ok).toBe(true);
    expect(validReport.clamped_max_query_results).toBe(DEFAULT_MAX_QUERY_RESULTS);
    expect(
      validReport.canonical_intents.map((i) => [
        i.script_priority,
        i.invocation_order,
        i.entity_id.index,
        i.entity_id.gen,
      ]),
    ).toEqual([
      [-1, 0, ENTITY_ID_INVALID.index, ENTITY_ID_INVALID.gen],
      [0, 0, ENTITY_ID_INVALID.index, ENTITY_ID_INVALID.gen],
      [0, 0, ENTITY_ID_INVALID.index, ENTITY_ID_INVALID.gen],
      [5, 0, 1, 1],
    ]);
    expect(validReport.canonical_intents[3].floats.dx).toBe(0);
    expect(Object.is(validReport.canonical_intents[3].floats.dx, -0)).toBe(false);
    expect(validReport.canonical_intents[0].clamped_max_results).toBe(DEFAULT_MAX_QUERY_RESULTS);
    expect(validReport.canonical_intents[2].payload_json).toBe('{"a":2,"z":1}');

    // Error parity: ERR_CAPABILITY_DENIED, script_invalid_float, ERR_PAYLOAD_TOO_LARGE.
    const errReport = client.validateScriptIntentJson({
      capabilities: ['emit_event'],
      max_event_bytes: 16,
      intents: [
        { kind: 'despawn', entity_id: { index: 1, gen: 1 } },
        { kind: 'emit_cue', floats: { intensity: 'NaN' } },
        { kind: 'emit_event', payload_json: '{"msg":"way too long for 16 bytes"}' },
      ],
    });
    expect(errReport.ok).toBe(false);
    expect(errReport.error_codes).toContain('ERR_CAPABILITY_DENIED');
    expect(errReport.error_codes).toContain('script_invalid_float');
    expect(errReport.error_codes).toContain('ERR_PAYLOAD_TOO_LARGE');
  });
});
