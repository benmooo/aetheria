import { textDecoder, textEncoder } from './canonical';
import { encodeBusEventsCanonicalJson } from './queryBridge';
import {
  ScriptHostError,
  type ScriptAabb,
  type ScriptBusEvent,
  type ScriptCastShape,
  type ScriptEntityId,
  type ScriptInputState,
  type ScriptRaycastHit,
  type ScriptShapeCastHit,
  type ScriptVec2,
} from './types';

const I64_MIN = BigInt('-9223372036854775808');

export interface ScriptHostImportTarget {
  get_pos(id: ScriptEntityId): ScriptVec2 | null;
  get_hp_bp(id: ScriptEntityId): number | bigint | null;
  get_input(playerId: number): ScriptInputState | null;
  get_component_json(id: ScriptEntityId, component: string): string | null;
  query_radius(center: ScriptVec2, radius: number, tag: string, maxResults: number): ScriptEntityId[];
  query_aabb(bounds: ScriptAabb, tag: string, maxResults: number): ScriptEntityId[];
  query_tag(tag: string, maxResults: number): ScriptEntityId[];
  query_raycast(
    origin: ScriptVec2,
    dir: ScriptVec2,
    maxDistance: number,
    tag: string,
    maxResults: number,
  ): ScriptRaycastHit[];
  query_shapecast(
    origin: ScriptVec2,
    dir: ScriptVec2,
    shape: ScriptCastShape,
    maxDistance: number,
    tag: string,
    maxResults: number,
  ): ScriptShapeCastHit[];
  read_bus_events(kind: string, sinceSeq: number | bigint, maxResults: number): ScriptBusEvent[];
  spawn_prefab(prefab: string, pos: ScriptVec2): ScriptEntityId | null;
  despawn(id: ScriptEntityId): void;
  patch_component_json(id: ScriptEntityId, component: string, patchJson: string): void;
  apply_impulse(id: ScriptEntityId, dx: number, dy: number): void;
  request_level_transition(levelId: string, entrySpawn: string): void;
  emit_event(eventKind: string, payloadJson: string): void;
  emit_cue(cueId: string, pos: ScriptVec2, intensity: number): void;
  emit_ui_signal(key: string, valueJson: string): void;
  rng_next_u32(stream: number): number;
}

export function buildHostImports(
  session: ScriptHostImportTarget,
  getMemory: () => WebAssembly.Memory | null,
  failTrap: (err: ScriptHostError) => never,
): WebAssembly.ModuleImports {
  const requireMem = (): WebAssembly.Memory => {
    const mem = getMemory();
    if (!mem) {
      failTrap(
        new ScriptHostError('script_trapped', 'guest module does not export linear `memory`'),
      );
    }
    return mem;
  };

  const readStr = (ptr: number, len: number): string => {
    const mem = requireMem();
    const start = ptr >>> 0;
    const count = len >>> 0;
    const end = start + count;
    if (end > mem.buffer.byteLength) {
      failTrap(
        new ScriptHostError(
          'script_trapped',
          `guest string read [${start}..${end}) out of bounds (len=${mem.buffer.byteLength})`,
        ),
      );
    }
    const slice = new Uint8Array(mem.buffer, start, count);
    try {
      return textDecoder.decode(slice);
    } catch {
      failTrap(new ScriptHostError('script_trapped', 'guest string is not valid UTF-8'));
    }
  };

  const writeBytes = (ptr: number, bytes: Uint8Array): void => {
    const mem = requireMem();
    const start = ptr >>> 0;
    const end = start + bytes.byteLength;
    if (end > mem.buffer.byteLength) {
      failTrap(new ScriptHostError('script_trapped', 'guest memory write out of bounds'));
    }
    new Uint8Array(mem.buffer, start, bytes.byteLength).set(bytes);
  };

  const writeEntityIds = (outPtr: number, ids: ReadonlyArray<ScriptEntityId>): number => {
    if (ids.length > 0) {
      const buf = new Uint8Array(ids.length * 8);
      const view = new DataView(buf.buffer);
      for (let i = 0; i < ids.length; i++) {
        view.setUint32(i * 8, ids[i].index >>> 0, true);
        view.setUint32(i * 8 + 4, ids[i].gen >>> 0, true);
      }
      writeBytes(outPtr, buf);
    }
    return ids.length | 0;
  };

  const writeCastHits = (outPtr: number, hits: ReadonlyArray<ScriptRaycastHit>): number => {
    if (hits.length > 0) {
      const buf = new Uint8Array(hits.length * 32);
      const view = new DataView(buf.buffer);
      for (let i = 0; i < hits.length; i++) {
        const base = i * 32;
        const h = hits[i];
        view.setUint32(base, h.entity.index >>> 0, true);
        view.setUint32(base + 4, h.entity.gen >>> 0, true);
        view.setFloat32(base + 8, h.distance, true);
        view.setFloat32(base + 12, h.point.x, true);
        view.setFloat32(base + 16, h.point.y, true);
        view.setFloat32(base + 20, h.normal.x, true);
        view.setFloat32(base + 24, h.normal.y, true);
        view.setUint8(base + 28, h.is_sensor ? 1 : 0);
      }
      writeBytes(outPtr, buf);
    }
    return hits.length | 0;
  };

  return {
    get_pos: (index: number, gen: number, outPtr: number): number => {
      const pos = session.get_pos({ index: index >>> 0, gen: gen >>> 0 });
      if (!pos) return 0;
      const buf = new Uint8Array(8);
      const view = new DataView(buf.buffer);
      view.setFloat32(0, pos.x, true);
      view.setFloat32(4, pos.y, true);
      writeBytes(outPtr, buf);
      return 1;
    },
    get_hp_bp: (index: number, gen: number): bigint => {
      const hp = session.get_hp_bp({ index: index >>> 0, gen: gen >>> 0 });
      if (hp === null) return I64_MIN;
      return typeof hp === 'bigint' ? hp : BigInt(Math.trunc(hp));
    },
    get_input: (playerId: number, outPtr: number): number => {
      const input = session.get_input(playerId >>> 0);
      if (!input) return 0;
      const buf = new Uint8Array(12);
      const view = new DataView(buf.buffer);
      view.setUint8(0, input.player_id & 0xff);
      view.setInt8(1, input.move_x);
      view.setInt8(2, input.move_y);
      view.setUint8(3, 0);
      view.setInt16(4, input.aim_x, true);
      view.setInt16(6, input.aim_y, true);
      view.setUint32(8, input.action_bits >>> 0, true);
      writeBytes(outPtr, buf);
      return 1;
    },
    get_component_json: (
      index: number,
      gen: number,
      compPtr: number,
      compLen: number,
      outPtr: number,
      outCap: number,
    ): number => {
      const component = readStr(compPtr, compLen);
      const json = session.get_component_json({ index: index >>> 0, gen: gen >>> 0 }, component);
      if (json === null) return -1;
      const bytes = textEncoder.encode(json);
      if (bytes.byteLength > (outCap >>> 0)) return -2;
      writeBytes(outPtr, bytes);
      return bytes.byteLength | 0;
    },
    query_radius: (
      cx: number,
      cy: number,
      radius: number,
      tagPtr: number,
      tagLen: number,
      maxResults: number,
      outPtr: number,
    ): number => {
      const tag = readStr(tagPtr, tagLen);
      const ids = session.query_radius({ x: cx, y: cy }, radius, tag, maxResults >>> 0);
      return writeEntityIds(outPtr, ids);
    },
    query_aabb: (
      minX: number,
      minY: number,
      maxX: number,
      maxY: number,
      tagPtr: number,
      tagLen: number,
      maxResults: number,
      outPtr: number,
    ): number => {
      const tag = readStr(tagPtr, tagLen);
      const ids = session.query_aabb(
        { min_x: minX, min_y: minY, max_x: maxX, max_y: maxY },
        tag,
        maxResults >>> 0,
      );
      return writeEntityIds(outPtr, ids);
    },
    query_tag: (tagPtr: number, tagLen: number, maxResults: number, outPtr: number): number => {
      const tag = readStr(tagPtr, tagLen);
      const ids = session.query_tag(tag, maxResults >>> 0);
      return writeEntityIds(outPtr, ids);
    },
    query_raycast: (
      ox: number,
      oy: number,
      dx: number,
      dy: number,
      maxDist: number,
      tagPtr: number,
      tagLen: number,
      maxResults: number,
      outPtr: number,
    ): number => {
      const tag = readStr(tagPtr, tagLen);
      const hits = session.query_raycast(
        { x: ox, y: oy },
        { x: dx, y: dy },
        maxDist,
        tag,
        maxResults >>> 0,
      );
      return writeCastHits(outPtr, hits);
    },
    query_shapecast: (
      ox: number,
      oy: number,
      dx: number,
      dy: number,
      shapeKind: number,
      paramA: number,
      paramB: number,
      maxDist: number,
      tagPtr: number,
      tagLen: number,
      maxResults: number,
      outPtr: number,
    ): number => {
      const kind = shapeKind >>> 0;
      let shape: ScriptCastShape;
      if (kind === 0) {
        shape = { kind: 'circle', radius: paramA };
      } else if (kind === 1) {
        shape = { kind: 'cuboid', half_width: paramA, half_height: paramB };
      } else {
        failTrap(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `query_shapecast unknown shape_kind ${kind}`,
          ),
        );
      }
      const tag = readStr(tagPtr, tagLen);
      const hits = session.query_shapecast(
        { x: ox, y: oy },
        { x: dx, y: dy },
        shape,
        maxDist,
        tag,
        maxResults >>> 0,
      );
      return writeCastHits(outPtr, hits);
    },
    read_bus_events: (
      kindPtr: number,
      kindLen: number,
      sinceSeq: number | bigint,
      maxResults: number,
      outPtr: number,
      outCap: number,
    ): number => {
      const kind = readStr(kindPtr, kindLen);
      const normalizedSinceSeq =
        typeof sinceSeq === 'bigint' ? BigInt.asUintN(64, sinceSeq) : sinceSeq;
      const events = session.read_bus_events(kind, normalizedSinceSeq, maxResults >>> 0);
      const bytes = textEncoder.encode(encodeBusEventsCanonicalJson(events));
      if (bytes.byteLength > (outCap >>> 0)) return -2;
      writeBytes(outPtr, bytes);
      return bytes.byteLength | 0;
    },
    spawn_prefab: (prefabPtr: number, prefabLen: number, x: number, y: number): number => {
      const prefab = readStr(prefabPtr, prefabLen);
      session.spawn_prefab(prefab, { x, y });
      return 0;
    },
    despawn: (index: number, gen: number): number => {
      session.despawn({ index: index >>> 0, gen: gen >>> 0 });
      return 0;
    },
    patch_component_json: (
      index: number,
      gen: number,
      compPtr: number,
      compLen: number,
      patchPtr: number,
      patchLen: number,
    ): number => {
      const component = readStr(compPtr, compLen);
      const patchJson = readStr(patchPtr, patchLen);
      session.patch_component_json({ index: index >>> 0, gen: gen >>> 0 }, component, patchJson);
      return 0;
    },
    apply_impulse: (index: number, gen: number, dx: number, dy: number): number => {
      session.apply_impulse({ index: index >>> 0, gen: gen >>> 0 }, dx, dy);
      return 0;
    },
    request_level_transition: (
      levelPtr: number,
      levelLen: number,
      spawnPtr: number,
      spawnLen: number,
    ): number => {
      const levelId = readStr(levelPtr, levelLen);
      const entrySpawn = readStr(spawnPtr, spawnLen);
      session.request_level_transition(levelId, entrySpawn);
      return 0;
    },
    emit_event: (
      kindPtr: number,
      kindLen: number,
      payloadPtr: number,
      payloadLen: number,
    ): number => {
      const kind = readStr(kindPtr, kindLen);
      const payload = readStr(payloadPtr, payloadLen);
      session.emit_event(kind, payload);
      return 0;
    },
    emit_cue: (
      cuePtr: number,
      cueLen: number,
      x: number,
      y: number,
      intensity: number,
    ): number => {
      const cueId = readStr(cuePtr, cueLen);
      session.emit_cue(cueId, { x, y }, intensity);
      return 0;
    },
    emit_ui_signal: (
      keyPtr: number,
      keyLen: number,
      valPtr: number,
      valLen: number,
    ): number => {
      const key = readStr(keyPtr, keyLen);
      const valueJson = readStr(valPtr, valLen);
      session.emit_ui_signal(key, valueJson);
      return 0;
    },
    rng_next_u32: (stream: number): number => {
      return session.rng_next_u32(stream >>> 0) | 0;
    },
  };
}
