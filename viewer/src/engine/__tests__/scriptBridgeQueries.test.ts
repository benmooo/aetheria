import { describe, expect, test } from 'bun:test';
import {
  HOST_MODULE_NAME,
  ScriptHostSession,
  ScriptQueryBridge,
  runScriptModuleWithHost,
  type ScriptBusEvent,
  type ScriptRaycastHit,
  type ScriptShapeCastHit,
  type ScriptWorldView,
} from '../scriptBridge';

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

function sleb128BigInt(value: bigint): number[] {
  const out: number[] = [];
  let v = value;
  let more = true;
  while (more) {
    const byteNum = Number(v & 0x7fn);
    v >>= 7n;
    const signBit = (byteNum & 0x40) !== 0;
    if ((v === 0n && !signBit) || (v === -1n && signBit)) {
      more = false;
    } else {
      out.push(byteNum | 0x80);
      continue;
    }
    out.push(byteNum);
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

function makeQueryWorld(): ScriptWorldView {
  const rayHits: ScriptRaycastHit[] = [
    {
      entity: { index: 10, gen: 1 },
      distance: 56.0,
      point: { x: 56.0, y: -0.0 },
      normal: { x: -1.0, y: -0.0 },
      is_sensor: false,
    },
    {
      entity: { index: 4, gen: 2 },
      distance: 15.0,
      point: { x: 15.0, y: 0.0 },
      normal: { x: -1.0, y: 0.0 },
      is_sensor: false,
    },
  ];
  const shapeHits: ScriptShapeCastHit[] = [
    {
      entity: { index: 2, gen: 1 },
      distance: 30.0,
      point: { x: 30.0, y: 0.0 },
      normal: { x: -1.0, y: 0.0 },
      is_sensor: true,
    },
  ];
  const events: ScriptBusEvent[] = [
    { tick: 5, seq: 12, kind: 'damage_applied', payload_json: '{"z":1,"a":-0}' },
    { tick: 4, seq: 8, kind: 'damage_applied', payload_json: '{"hp_bp":9000}' },
    { tick: 5, seq: 13, kind: 'coin_picked', payload_json: '{"gold_bp":1000}' },
  ];

  return {
    query_raycast: () => rayHits,
    query_shapecast: () => shapeHits,
    read_bus_events: () => events,
  };
}

describe('scriptBridge query_raycast, query_shapecast, and read_bus_events', () => {
  test('ScriptQueryBridge validates floats/shapes, sorts hits canonically, and meters fuel', () => {
    const session = new ScriptHostSession(
      {
        module_id: 'query_bridge_ts',
        fuel_per_tick: 100,
        capabilities: ['read_world'],
      },
      makeQueryWorld(),
      5,
    );
    const bridge = new ScriptQueryBridge(session);

    const rays = bridge.query_raycast({ x: 0, y: -0 }, { x: 1, y: 0 }, 100, 'enemy', 16);
    expect(rays.length).toBe(2);
    expect(rays[0].entity).toEqual({ index: 4, gen: 2 });
    expect(rays[0].distance).toBe(15);
    expect(Object.is(rays[1].point.y, 0)).toBe(true);
    expect(Object.is(rays[1].point.y, -0)).toBe(false);

    const swept = bridge.query_shapecast(
      { x: 0, y: 0 },
      { x: 1, y: 0 },
      { kind: 'circle', radius: 2 },
      100,
      'wall',
      8,
    );
    expect(swept.length).toBe(1);
    expect(swept[0].entity).toEqual({ index: 2, gen: 1 });
    expect(swept[0].is_sensor).toBe(true);

    const events = bridge.read_bus_events('damage_applied', 8, 16);
    expect(events.map((e) => e.seq)).toEqual([8, 12]);
    expect(events[1].payload_json).toBe('{"a":0,"z":1}');

    // 6 + 6 + 4 = 16
    expect(session.fuelConsumed).toBe(16);
    expect(session.finish(null).ok).toBe(true);
  });

  test('rejects NaN, zero direction, invalid shape dimensions, and missing read_world capability', () => {
    const session = new ScriptHostSession(
      { module_id: 'bad_queries', fuel_per_tick: 100, capabilities: ['read_world'] },
      makeQueryWorld(),
      1,
    );
    expect(() =>
      session.query_raycast({ x: Number.NaN, y: 0 }, { x: 1, y: 0 }, 10, '', 4),
    ).toThrow();
    expect(() =>
      session.query_raycast({ x: 0, y: 0 }, { x: 0, y: -0 }, 10, '', 4),
    ).toThrow();
    expect(() =>
      session.query_shapecast(
        { x: 0, y: 0 },
        { x: 1, y: 0 },
        { kind: 'cuboid', half_width: 0, half_height: 2 },
        10,
        '',
        4,
      ),
    ).toThrow();

    const noCap = new ScriptHostSession(
      { module_id: 'no_cap', fuel_per_tick: 100, capabilities: [] },
      makeQueryWorld(),
      1,
    );
    expect(() => noCap.read_bus_events('', 0, 4)).toThrow();
  });

  test('WASM guest calls query_raycast, query_shapecast, and read_bus_events through hostImports', () => {
    const enc = new TextEncoder();
    const enemyBytes = [...enc.encode('enemy')];
    const wallBytes = [...enc.encode('wall')];
    const kindBytes = [...enc.encode('damage_applied')];
    const outKindBytes = [...enc.encode('bus_copy')];

    // Memory map:
    // 0: "enemy", 16: "wall", 32: "damage_applied", 64: "bus_copy"
    // 256: raycast hits (2 * 32 = 64 bytes)
    // 512: shapecast hits (1 * 32 = 32 bytes)
    // 1024: read_bus_events JSON buffer
    const wasm = encodeWasmModule({
      types: [
        funcType([F32, F32, F32, F32, F32, I32, I32, I32, I32], [I32]), // 0: query_raycast
        funcType([F32, F32, F32, F32, I32, F32, F32, F32, I32, I32, I32, I32], [I32]), // 1: query_shapecast
        funcType([I32, I32, I64, I32, I32, I32], [I32]), // 2: read_bus_events
        funcType([I32, I32, F32, F32], [I32]), // 3: apply_impulse
        funcType([I32, I32, I32, I32], [I32]), // 4: emit_event
        funcType([I64, I32], [I32]), // 5: on_tick
      ],
      imports: [
        { module: HOST_MODULE_NAME, name: 'query_raycast', typeIdx: 0 },
        { module: HOST_MODULE_NAME, name: 'query_shapecast', typeIdx: 1 },
        { module: HOST_MODULE_NAME, name: 'read_bus_events', typeIdx: 2 },
        { module: HOST_MODULE_NAME, name: 'apply_impulse', typeIdx: 3 },
        { module: HOST_MODULE_NAME, name: 'emit_event', typeIdx: 4 },
      ],
      funcs: [
        {
          typeIdx: 5,
          body: [
            // call query_raycast -> drop count (verified via loaded hit bytes)
            0x43, ...f32Bytes(0),
            0x43, ...f32Bytes(-0),
            0x43, ...f32Bytes(1),
            0x43, ...f32Bytes(0),
            0x43, ...f32Bytes(100),
            0x41, ...sleb128(0),
            0x41, ...sleb128(enemyBytes.length),
            0x41, ...sleb128(8),
            0x41, ...sleb128(256),
            0x10, 0x00,
            0x1a,
            // call query_shapecast(circle r=2.0) -> drop count
            0x43, ...f32Bytes(0),
            0x43, ...f32Bytes(0),
            0x43, ...f32Bytes(1),
            0x43, ...f32Bytes(0),
            0x41, ...sleb128(0),
            0x43, ...f32Bytes(2),
            0x43, ...f32Bytes(0),
            0x43, ...f32Bytes(100),
            0x41, ...sleb128(16),
            0x41, ...sleb128(wallBytes.length),
            0x41, ...sleb128(8),
            0x41, ...sleb128(512),
            0x10, 0x01,
            0x1a,
            // call apply_impulse(rayHit[0].index, rayHit[0].gen, rayHit[0].dist, shapeHit[0].dist)
            0x41, ...sleb128(256), 0x28, 0x02, 0x00,
            0x41, ...sleb128(260), 0x28, 0x02, 0x00,
            0x41, ...sleb128(264), 0x2a, 0x02, 0x00,
            0x41, ...sleb128(520), 0x2a, 0x02, 0x00,
            0x10, 0x03,
            0x1a,
            // call read_bus_events("damage_applied", 8, 8, 1024, 1024) -> len; emit_event("bus_copy", ptr 1024, len)
            0x41, ...sleb128(64),
            0x41, ...sleb128(outKindBytes.length),
            0x41, ...sleb128(1024),
            0x41, ...sleb128(32),
            0x41, ...sleb128(kindBytes.length),
            0x42, ...sleb128BigInt(8n),
            0x41, ...sleb128(8),
            0x41, ...sleb128(1024),
            0x41, ...sleb128(1024),
            0x10, 0x02, // returns json_len
            0x10, 0x04, // emit_event(64, len, 1024, json_len)
            0x1a,
            0x41, 0x00,
          ],
        },
      ],
      memoryPages: 1,
      exports: [
        { name: 'memory', kind: 0x02, index: 0 },
        { name: 'on_tick', kind: 0x00, index: 5 },
      ],
      data: [
        { offset: 0, bytes: enemyBytes },
        { offset: 16, bytes: wallBytes },
        { offset: 32, bytes: kindBytes },
        { offset: 64, bytes: outKindBytes },
      ],
    });

    const out = runScriptModuleWithHost({
      module: wasm,
      meta: {
        module_id: 'wasm_queries_ts',
        fuel_per_tick: 100,
        capabilities: ['read_world', 'apply_impulse', 'emit_event'],
      },
      world: makeQueryWorld(),
      tick: 5,
      dtTicks: 1,
    });

    expect(out.ok).toBe(true);
    expect(out.violations).toEqual([]);
    // 6 + 6 + 2 + 4 + 2 = 20
    expect(out.fuel_consumed).toBe(20);
    expect(out.intents.length).toBe(2);
    expect(out.intents[0]).toEqual({
      kind: 'ApplyImpulse',
      entity: { index: 4, gen: 2 },
      dx: 15,
      dy: 30,
    });
    const ev = out.intents[1];
    expect(ev.kind).toBe('EmitEvent');
    if (ev.kind === 'EmitEvent') {
      expect(ev.event_kind).toBe('bus_copy');
      const parsed = JSON.parse(ev.payload_json) as ScriptBusEvent[];
      expect(parsed.map((item) => item.seq)).toEqual([8, 12]);
      expect(parsed[1].payload_json).toBe('{"a":0,"z":1}');
    }
  });

  test('WASM i64(-1n) u64::MAX since_seq returns empty array matching Wasmtime u64 parity', () => {
    const session = new ScriptHostSession(
      {
        module_id: 'u64_max_since_seq_ts',
        fuel_per_tick: 100,
        capabilities: ['read_world'],
      },
      makeQueryWorld(),
      5,
    );
    const mem = new WebAssembly.Memory({ initial: 1 });
    const imports = session.buildImports(() => mem);
    const bytesWritten = (imports.read_bus_events as (
      kindPtr: number,
      kindLen: number,
      sinceSeq: bigint,
      maxResults: number,
      outPtr: number,
      outCap: number,
    ) => number)(0, 0, -1n, 16, 64, 512);
    expect(bytesWritten).toBe(2);
    const json = new TextDecoder().decode(new Uint8Array(mem.buffer, 64, bytesWritten));
    expect(json).toBe('[]');
  });
});
