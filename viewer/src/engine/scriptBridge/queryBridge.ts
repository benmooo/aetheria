import {
  canonicalizeF32,
  canonicalizeJsonValue,
  compareEntityIds,
} from './canonical';
import {
  ScriptHostError,
  type ScriptBusEvent,
  type ScriptCastShape,
  type ScriptRaycastHit,
  type ScriptShapeCastHit,
  type ScriptVec2,
  type ScriptWorldView,
} from './types';

export interface QueryBridgeContext {
  requireReadWorld(): void;
  consumeFuel(amount: number): void;
  validateF32(value: number, field: string): number;
  validateVec2(v: ScriptVec2, field: string): ScriptVec2;
  fail(err: ScriptHostError): never;
  maxQueryResults: number;
  world: ScriptWorldView;
}

const f32SortBuf = new ArrayBuffer(4);
const f32SortView = new DataView(f32SortBuf);

function f32OrderKey(value: number): number {
  f32SortView.setFloat32(0, value, true);
  return f32SortView.getUint32(0, true) >>> 0;
}

function validateRayArgs(
  ctx: QueryBridgeContext,
  origin: ScriptVec2,
  dir: ScriptVec2,
  maxDistance: number,
  prefix: string,
): { origin: ScriptVec2; dir: ScriptVec2; maxDistance: number } {
  const normOrigin = ctx.validateVec2(origin, `${prefix}.origin`);
  const normDir = ctx.validateVec2(dir, `${prefix}.dir`);
  if (normDir.x === 0 && normDir.y === 0) {
    ctx.fail(
      new ScriptHostError('ERR_INVALID_SCRIPT', `${prefix} dir must be non-zero`, {
        field: `${prefix}.dir`,
      }),
    );
  }
  const normDist = ctx.validateF32(maxDistance, `${prefix}.max_distance`);
  if (normDist < 0) {
    ctx.fail(
      new ScriptHostError('ERR_INVALID_SCRIPT', `${prefix} max_distance must be non-negative`, {
        field: `${prefix}.max_distance`,
      }),
    );
  }
  return { origin: normOrigin, dir: normDir, maxDistance: normDist };
}

function validateCastShape(
  ctx: QueryBridgeContext,
  shape: ScriptCastShape,
): ScriptCastShape {
  if (shape.kind === 'circle') {
    const radius = ctx.validateF32(shape.radius, 'query_shapecast.shape.radius');
    if (radius <= 0) {
      ctx.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          'query_shapecast circle radius must be > 0.0',
          { field: 'query_shapecast.shape.radius' },
        ),
      );
    }
    return { kind: 'circle', radius };
  }
  const half_width = ctx.validateF32(shape.half_width, 'query_shapecast.shape.half_width');
  const half_height = ctx.validateF32(shape.half_height, 'query_shapecast.shape.half_height');
  if (half_width <= 0 || half_height <= 0) {
    ctx.fail(
      new ScriptHostError(
        'ERR_INVALID_SCRIPT',
        'query_shapecast cuboid half_extents must be > 0.0',
        { field: 'query_shapecast.shape' },
      ),
    );
  }
  return { kind: 'cuboid', half_width, half_height };
}

function normalizeHits<T extends ScriptRaycastHit>(
  raw: ReadonlyArray<T>,
  clampedMax: number,
): T[] {
  const out: T[] = [];
  for (const h of raw) {
    if (
      !Number.isFinite(h.distance) ||
      h.distance < 0 ||
      !Number.isFinite(h.point.x) ||
      !Number.isFinite(h.point.y) ||
      !Number.isFinite(h.normal.x) ||
      !Number.isFinite(h.normal.y)
    ) {
      continue;
    }
    out.push({
      ...h,
      entity: { index: h.entity.index >>> 0, gen: h.entity.gen >>> 0 },
      distance: canonicalizeF32(h.distance, 'hit.distance'),
      point: {
        x: canonicalizeF32(h.point.x, 'hit.point.x'),
        y: canonicalizeF32(h.point.y, 'hit.point.y'),
      },
      normal: {
        x: canonicalizeF32(h.normal.x, 'hit.normal.x'),
        y: canonicalizeF32(h.normal.y, 'hit.normal.y'),
      },
      is_sensor: Boolean(h.is_sensor),
    });
  }
  out.sort((a, b) => {
    const da = f32OrderKey(a.distance);
    const db = f32OrderKey(b.distance);
    if (da !== db) return da < db ? -1 : 1;
    return compareEntityIds(a.entity, b.entity);
  });
  return out.slice(0, clampedMax);
}

export function execQueryRaycast(
  ctx: QueryBridgeContext,
  origin: ScriptVec2,
  dir: ScriptVec2,
  maxDistance: number,
  tag: string,
  maxResults: number,
): ScriptRaycastHit[] {
  ctx.requireReadWorld();
  ctx.consumeFuel(6);
  const args = validateRayArgs(ctx, origin, dir, maxDistance, 'query_raycast');
  const clampedMax = Math.min(Math.max(0, maxResults >>> 0), ctx.maxQueryResults);
  const raw = ctx.world.query_raycast?.(args.origin, args.dir, args.maxDistance, tag, clampedMax) ?? [];
  return normalizeHits(raw, clampedMax);
}

export function execQueryShapecast(
  ctx: QueryBridgeContext,
  origin: ScriptVec2,
  dir: ScriptVec2,
  shape: ScriptCastShape,
  maxDistance: number,
  tag: string,
  maxResults: number,
): ScriptShapeCastHit[] {
  ctx.requireReadWorld();
  ctx.consumeFuel(6);
  const args = validateRayArgs(ctx, origin, dir, maxDistance, 'query_shapecast');
  const normShape = validateCastShape(ctx, shape);
  const clampedMax = Math.min(Math.max(0, maxResults >>> 0), ctx.maxQueryResults);
  const raw =
    ctx.world.query_shapecast?.(args.origin, args.dir, normShape, args.maxDistance, tag, clampedMax) ??
    [];
  return normalizeHits(raw, clampedMax);
}

const MAX_SAFE_INT_BIG = BigInt(Number.MAX_SAFE_INTEGER);

export function execReadBusEvents(
  ctx: QueryBridgeContext,
  kind: string,
  sinceSeq: number | bigint,
  maxResults: number,
): ScriptBusEvent[] {
  ctx.requireReadWorld();
  ctx.consumeFuel(4);
  const minSeqBig =
    typeof sinceSeq === 'bigint'
      ? BigInt.asUintN(64, sinceSeq)
      : BigInt(Number.isFinite(sinceSeq) && sinceSeq >= 0 ? Math.floor(sinceSeq) : 0);
  const worldMinSeq = Number(minSeqBig > MAX_SAFE_INT_BIG ? MAX_SAFE_INT_BIG : minSeqBig);
  const clampedMax = Math.min(Math.max(0, maxResults >>> 0), ctx.maxQueryResults);
  const raw = ctx.world.read_bus_events?.(kind, worldMinSeq, clampedMax) ?? [];
  const filtered: ScriptBusEvent[] = [];
  for (const ev of raw) {
    if (!Number.isFinite(ev.seq)) {
      continue;
    }
    const evSeqFloor = Math.floor(ev.seq);
    if (evSeqFloor < 0 || BigInt(evSeqFloor) < minSeqBig || (kind.length > 0 && ev.kind !== kind)) {
      continue;
    }
    let payloadJson = ev.payload_json;
    try {
      const parsed = JSON.parse(ev.payload_json);
      payloadJson = JSON.stringify(canonicalizeJsonValue(parsed));
    } catch {
      // Preserve non-JSON payloads verbatim just like Rust.
    }
    filtered.push({
      tick: Math.max(0, Math.floor(ev.tick)),
      seq: evSeqFloor,
      kind: ev.kind,
      payload_json: payloadJson,
    });
  }
  filtered.sort((a, b) => {
    if (a.tick !== b.tick) return a.tick < b.tick ? -1 : 1;
    if (a.seq !== b.seq) return a.seq < b.seq ? -1 : 1;
    return a.kind < b.kind ? -1 : a.kind > b.kind ? 1 : 0;
  });
  return filtered.slice(0, clampedMax);
}

export function encodeBusEventsCanonicalJson(events: ReadonlyArray<ScriptBusEvent>): string {
  return JSON.stringify(events.map((ev) => canonicalizeJsonValue(ev)));
}

/** Convenience wrapper matching Rust `ScriptQueryBridge`. */
export class ScriptQueryBridge {
  constructor(
    private readonly target: {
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
      read_bus_events(
        kind: string,
        sinceSeq: number | bigint,
        maxResults: number,
      ): ScriptBusEvent[];
    },
  ) {}

  query_raycast(
    origin: ScriptVec2,
    dir: ScriptVec2,
    maxDistance: number,
    tag: string,
    maxResults: number,
  ): ScriptRaycastHit[] {
    return this.target.query_raycast(origin, dir, maxDistance, tag, maxResults);
  }

  query_shapecast(
    origin: ScriptVec2,
    dir: ScriptVec2,
    shape: ScriptCastShape,
    maxDistance: number,
    tag: string,
    maxResults: number,
  ): ScriptShapeCastHit[] {
    return this.target.query_shapecast(origin, dir, shape, maxDistance, tag, maxResults);
  }

  read_bus_events(
    kind: string,
    sinceSeq: number | bigint,
    maxResults: number,
  ): ScriptBusEvent[] {
    return this.target.read_bus_events(kind, sinceSeq, maxResults);
  }
}
