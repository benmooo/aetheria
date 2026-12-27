import {
  DEFAULT_COLOR_GRADING,
  INSTANCE_FLOATS,
  LIGHT_UNIFORM_FLOATS,
  MAX_SCENE_LIGHTS,
  sanitizeColorGrading,
  type BatchSortReport,
  type ColorGradingConfig,
  type DrawBatch,
  type NormalLightEval,
  type NormalPointLight2D,
  type PackedSceneBuffers,
  type RenderInstance,
  type RenderScene,
  type RenderSortKey,
  type SceneBlendMode,
  type SceneShapeKind,
  type ScreenTransition,
  type ScreenTransitionKind,
  type SortableDrawItem,
  type TileChunk,
} from './types';

export const DEFAULT_NORMAL2D_SHININESS = 24;

function sanitizeFinite(v: number, fallback: number): number {
  return Number.isFinite(v) ? v : fallback;
}

export function normalizeNormal3(n: readonly [number, number, number]): [number, number, number] {
  if (!Number.isFinite(n[0]) || !Number.isFinite(n[1]) || !Number.isFinite(n[2])) {
    return [0, 0, 1];
  }
  const lenSq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
  if (lenSq < 1e-8) return [0, 0, 1];
  const inv = 1 / Math.sqrt(lenSq);
  return [n[0] * inv, n[1] * inv, n[2] * inv];
}

/**
 * Pure TypeScript Normal2D point-light diffuse + Blinn-Phong specular evaluator
 * matching `aetheria-render::lighting2d` and `WEBGPU_LIGHTING_WGSL` (`eval_normal_point_light_2d`).
 */
export function evaluateNormalPointLight2D(
  light: NormalPointLight2D,
  worldPos: readonly [number, number],
  normal: readonly [number, number, number] = [0, 0, 1],
  shininess = DEFAULT_NORMAL2D_SHININESS,
): NormalLightEval {
  if (!Number.isFinite(worldPos[0]) || !Number.isFinite(worldPos[1])) {
    return { diffuse: [0, 0, 0], specular: [0, 0, 0], attenuation: 0, ndotl: 0 };
  }
  const lx = sanitizeFinite(light.position[0], 0);
  const ly = sanitizeFinite(light.position[1], 0);
  const height = Math.max(1, sanitizeFinite(light.height, 48));
  const radius = Math.max(1, sanitizeFinite(light.radius, 1));
  const intensity = Math.max(0, sanitizeFinite(light.intensity, 0));
  const specStrength = Math.max(0, sanitizeFinite(light.specular_strength, 0));
  const exp = Math.max(1, sanitizeFinite(shininess, DEFAULT_NORMAL2D_SHININESS));

  const dx = lx - worldPos[0];
  const dy = ly - worldPos[1];
  const dist = Math.hypot(dx, dy);
  if (!Number.isFinite(dist) || dist >= radius || intensity <= 0) {
    return { diffuse: [0, 0, 0], specular: [0, 0, 0], attenuation: 0, ndotl: 0 };
  }

  const linear = Math.max(0, Math.min(1, 1 - dist / radius));
  const atten = linear * linear;
  const n = normalizeNormal3(normal);
  const lDir = normalizeNormal3([dx, -dy, height]);
  const ndotl = Math.max(0, n[0] * lDir[0] + n[1] * lDir[1] + n[2] * lDir[2]);
  const halfDir = normalizeNormal3([lDir[0], lDir[1], lDir[2] + 1]);
  const ndoth = Math.max(0, n[0] * halfDir[0] + n[1] * halfDir[1] + n[2] * halfDir[2]);
  const spec = Math.pow(ndoth, exp) * specStrength;

  const diffScale = intensity * atten * ndotl;
  const specScale = intensity * atten * spec;
  const lr = Math.max(0, sanitizeFinite(light.color[0], 0));
  const lg = Math.max(0, sanitizeFinite(light.color[1], 0));
  const lb = Math.max(0, sanitizeFinite(light.color[2], 0));

  return {
    diffuse: [lr * diffScale, lg * diffScale, lb * diffScale],
    specular: [lr * specScale, lg * specScale, lb * specScale],
    attenuation: atten,
    ndotl,
  };
}

export function evaluateNormalLighting2D(
  lights: readonly NormalPointLight2D[],
  worldPos: readonly [number, number],
  normal: readonly [number, number, number],
  albedo: readonly [number, number, number],
  ambient: readonly [number, number, number],
  shininess = DEFAULT_NORMAL2D_SHININESS,
): [number, number, number] {
  let diffR = Math.max(0, sanitizeFinite(ambient[0], 0));
  let diffG = Math.max(0, sanitizeFinite(ambient[1], 0));
  let diffB = Math.max(0, sanitizeFinite(ambient[2], 0));
  let specR = 0;
  let specG = 0;
  let specB = 0;

  for (const light of lights) {
    const ev = evaluateNormalPointLight2D(light, worldPos, normal, shininess);
    diffR += ev.diffuse[0];
    diffG += ev.diffuse[1];
    diffB += ev.diffuse[2];
    specR += ev.specular[0];
    specG += ev.specular[1];
    specB += ev.specular[2];
  }

  const ar = Math.max(0, sanitizeFinite(albedo[0], 0));
  const ag = Math.max(0, sanitizeFinite(albedo[1], 0));
  const ab = Math.max(0, sanitizeFinite(albedo[2], 0));
  return [ar * diffR + specR, ag * diffG + specG, ab * diffB + specB];
}

const SHAPE_CODES: Record<SceneShapeKind, number> = {
  rect: 0,
  rect_stroke: 1,
  circle: 2,
  ring: 3,
  line: 4,
};

function shapeCode(shape: SceneShapeKind): number {
  return SHAPE_CODES[shape] ?? 0;
}

function blendModeCode(mode: SceneBlendMode | undefined): number {
  return mode === 'additive' ? 1 : mode === 'multiply' ? 2 : 0;
}

const SORT_LAYER_MIN = -2048;
const SORT_LAYER_MAX = 2047;
const SORT_Y_MIN = -(1 << 21);
const SORT_Y_MAX = (1 << 21) - 1;
const SORT_MAT_MASK = 0x1fff;
const SORT_TEX_MASK = 0x1fff;
const SORT_BLEND_MASK = 0x0f;

export function makeRenderSortKey(
  layer: number,
  ySortBp: number,
  materialId = 0,
  textureId = 0,
  blendMode = 0,
): RenderSortKey {
  return {
    layer: Math.trunc(sanitizeFinite(layer, 0)),
    y_sort_bp: Math.trunc(sanitizeFinite(ySortBp, 0)),
    material_id: Math.max(0, Math.trunc(sanitizeFinite(materialId, 0))),
    texture_id: Math.max(0, Math.trunc(sanitizeFinite(textureId, 0))),
    blend_mode: Math.max(0, Math.trunc(sanitizeFinite(blendMode, 0))),
  };
}

/** Packs a `RenderSortKey` into a monotonic 64-bit unsigned BigInt matching `RenderSortKey::pack_u64`. */
export function packRenderSortKeyU64(key: RenderSortKey): bigint {
  const clampedLayer = Math.max(SORT_LAYER_MIN, Math.min(SORT_LAYER_MAX, Math.trunc(key.layer)));
  const clampedY = Math.max(SORT_Y_MIN, Math.min(SORT_Y_MAX, Math.trunc(key.y_sort_bp)));
  const matBits = BigInt(Math.max(0, Math.min(SORT_MAT_MASK, Math.trunc(key.material_id))));
  const texBits = BigInt(Math.max(0, Math.min(SORT_TEX_MASK, Math.trunc(key.texture_id))));
  const blendBits = BigInt(Math.max(0, Math.min(SORT_BLEND_MASK, Math.trunc(key.blend_mode))));
  const layerBits = BigInt(clampedLayer - SORT_LAYER_MIN);
  const yBits = BigInt(clampedY - SORT_Y_MIN);
  return (layerBits << 52n) | (yBits << 30n) | (matBits << 17n) | (texBits << 4n) | blendBits;
}

export function compareRenderSortKeys(a: RenderSortKey, b: RenderSortKey): number {
  if (a.layer !== b.layer) return a.layer < b.layer ? -1 : 1;
  if (a.y_sort_bp !== b.y_sort_bp) return a.y_sort_bp < b.y_sort_bp ? -1 : 1;
  if (a.material_id !== b.material_id) return a.material_id < b.material_id ? -1 : 1;
  if (a.texture_id !== b.texture_id) return a.texture_id < b.texture_id ? -1 : 1;
  if (a.blend_mode !== b.blend_mode) return a.blend_mode < b.blend_mode ? -1 : 1;
  return 0;
}

/**
 * Deterministically stable-sorts items by `RenderSortKey` and merges contiguous runs
 * sharing `(layer, material_id, texture_id, blend_mode)` matching Rust `sort_and_batch_draws`.
 */
export function sort_and_batch_draws<T>(
  items: readonly SortableDrawItem<T>[],
): { batches: DrawBatch<T>[]; report: BatchSortReport } {
  const inputCount = items.length;
  if (inputCount === 0) {
    return {
      batches: [],
      report: { input_count: 0, batch_count: 0, state_switches_saved: 0 },
    };
  }

  const indexed = items.map((entry, idx) => ({ entry, idx }));
  indexed.sort((a, b) => compareRenderSortKeys(a.entry.key, b.entry.key) || a.idx - b.idx);

  const batches: DrawBatch<T>[] = [];
  for (const { entry } of indexed) {
    const k = entry.key;
    const last = batches[batches.length - 1];
    if (
      last &&
      last.layer === k.layer &&
      last.material_id === k.material_id &&
      last.texture_id === k.texture_id &&
      last.blend_mode === k.blend_mode
    ) {
      last.items.push(entry.item);
    } else {
      batches.push({
        material_id: k.material_id,
        texture_id: k.texture_id,
        blend_mode: k.blend_mode,
        layer: k.layer,
        items: [entry.item],
      });
    }
  }

  const batchCount = batches.length;
  return {
    batches,
    report: {
      input_count: inputCount,
      batch_count: batchCount,
      state_switches_saved: Math.max(0, inputCount - batchCount),
    },
  };
}

export function instanceSortKey(inst: RenderInstance): RenderSortKey {
  const layer =
    inst.layer !== undefined && Number.isFinite(inst.layer)
      ? Math.trunc(inst.layer)
      : Math.round(sanitizeFinite(inst.z, 0) * 1000);
  const ySortBp = Math.round(sanitizeFinite(inst.y + inst.h * 0.5, 0) * 100);
  const materialId =
    inst.material_id !== undefined && Number.isFinite(inst.material_id)
      ? Math.max(0, Math.trunc(inst.material_id))
      : shapeCode(inst.shape);
  const textureId =
    inst.texture_id !== undefined && Number.isFinite(inst.texture_id)
      ? Math.max(0, Math.trunc(inst.texture_id))
      : 0;
  return makeRenderSortKey(layer, ySortBp, materialId, textureId, blendModeCode(inst.blend_mode));
}

export function computeCameraVisibleBounds(
  camX: number,
  camY: number,
  viewW: number,
  viewH: number,
  zoom: number,
): [number, number, number, number] {
  const z = Math.max(0.001, sanitizeFinite(zoom, 1.0));
  const hw = Math.max(1, sanitizeFinite(viewW, 1)) / (2.0 * z);
  const hh = Math.max(1, sanitizeFinite(viewH, 1)) / (2.0 * z);
  return [camX - hw, camY - hh, camX + hw, camY + hh];
}

export function tileChunkWorldBounds(chunk: TileChunk): [number, number, number, number] {
  const cols = Math.max(1, Math.trunc(sanitizeFinite(chunk.chunk_cols, 1)));
  const rows = Math.max(1, Math.trunc(sanitizeFinite(chunk.chunk_rows, 1)));
  const tileW = Math.max(1, sanitizeFinite(chunk.tile_size[0], 16));
  const tileH = Math.max(1, sanitizeFinite(chunk.tile_size[1], 16));
  const chunkW = cols * tileW;
  const chunkH = rows * tileH;
  const minX = sanitizeFinite(chunk.chunk_x, 0) * chunkW;
  const minY = sanitizeFinite(chunk.chunk_y, 0) * chunkH;
  return [minX, minY, minX + chunkW, minY + chunkH];
}

export function tileChunkIntersectsBounds(
  chunk: TileChunk,
  viewportBounds: readonly [number, number, number, number],
): boolean {
  const vx0 = sanitizeFinite(viewportBounds[0], 0);
  const vy0 = sanitizeFinite(viewportBounds[1], 0);
  const vx1 = sanitizeFinite(viewportBounds[2], 0);
  const vy1 = sanitizeFinite(viewportBounds[3], 0);
  const vminX = Math.min(vx0, vx1);
  const vmaxX = Math.max(vx0, vx1);
  const vminY = Math.min(vy0, vy1);
  const vmaxY = Math.max(vy0, vy1);
  const [cminX, cminY, cmaxX, cmaxY] = tileChunkWorldBounds(chunk);
  return cmaxX > vminX && cminX < vmaxX && cmaxY > vminY && cminY < vmaxY;
}

export function cullTileChunks(
  chunks: readonly TileChunk[],
  viewportBounds: readonly [number, number, number, number],
): TileChunk[] {
  return chunks
    .filter((c) => tileChunkIntersectsBounds(c, viewportBounds))
    .sort((a, b) => a.chunk_y - b.chunk_y || a.chunk_x - b.chunk_x);
}

function clampUnit(v: number, fallback = 1.0): number {
  return Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : fallback;
}

export function expandTileChunksForCamera(
  chunks: readonly TileChunk[],
  viewportBounds: readonly [number, number, number, number],
): SortableDrawItem<RenderInstance>[] {
  const visible = cullTileChunks(chunks, viewportBounds);
  const out: SortableDrawItem<RenderInstance>[] = [];
  for (const chunk of visible) {
    const [originX, originY] = tileChunkWorldBounds(chunk);
    const tileW = Math.max(1, sanitizeFinite(chunk.tile_size[0], 16));
    const tileH = Math.max(1, sanitizeFinite(chunk.tile_size[1], 16));
    const sortedCells = [...chunk.cells].sort(
      (a, b) => a.layer - b.layer || a.atlas_id - b.atlas_id || a.row - b.row || a.col - b.col || a.tile_id - b.tile_id,
    );
    for (const cell of sortedCells) {
      const wx = originX + Math.max(0, Math.trunc(sanitizeFinite(cell.col, 0))) * tileW;
      const wy = originY + Math.max(0, Math.trunc(sanitizeFinite(cell.row, 0))) * tileH;
      const tint = cell.tint ?? [1, 1, 1, 1];
      const layer = Math.trunc(sanitizeFinite(cell.layer, 0));
      const inst: RenderInstance = {
        shape: 'rect',
        x: wx,
        y: wy,
        w: tileW,
        h: tileH,
        z: layer * 0.01,
        color: [clampUnit(tint[0]), clampUnit(tint[1]), clampUnit(tint[2]), clampUnit(tint[3])],
        blend_mode: 'alpha',
        layer,
        material_id: 0,
        texture_id: Math.max(0, Math.trunc(sanitizeFinite(cell.atlas_id, 0))),
      };
      const key = makeRenderSortKey(layer, Math.round((wy + tileH * 0.5) * 100), 0, inst.texture_id ?? 0, 0);
      out.push({ key, item: inst });
    }
  }
  return out;
}

export class TilemapBatcher {
  private readonly chunks: TileChunk[] = [];
  clear(): void {
    this.chunks.length = 0;
  }
  addChunk(chunk: TileChunk): void {
    this.chunks.push(chunk);
  }
  cullChunks(viewportBounds: readonly [number, number, number, number]): TileChunk[] {
    return cullTileChunks(this.chunks, viewportBounds);
  }
  buildInstances(viewportBounds: readonly [number, number, number, number]): SortableDrawItem<RenderInstance>[] {
    return expandTileChunksForCamera(this.chunks, viewportBounds);
  }
}

export function screenTransitionKindCode(kind: ScreenTransitionKind): number {
  return kind === 'wipe_left' ? 1 : kind === 'wipe_right' ? 2 : kind === 'iris' ? 3 : 0;
}

export function packPostFxUniforms(
  scene: RenderScene,
  canvasWidth: number,
  canvasHeight: number,
  overrideExposure?: number,
  colorGrading?: ColorGradingConfig,
  transition?: ScreenTransition,
): Float32Array<ArrayBuffer> {
  const exposure =
    overrideExposure !== undefined && Number.isFinite(overrideExposure) && overrideExposure > 0
      ? overrideExposure
      : scene.postfx.exposure;
  const grading = sanitizeColorGrading(colorGrading ?? scene.color_grading ?? DEFAULT_COLOR_GRADING);
  const tr = transition ?? scene.transition;
  const trCol = tr ? tr.color_rgba : ([0, 0, 0, 0] as const);

  return new Float32Array([
    exposure, scene.postfx.bloom_threshold, scene.postfx.bloom_intensity, scene.postfx.bloom_radius,
    scene.postfx.vignette, scene.postfx.hitstop_active ? 1.0 : 0.0, 1 / Math.max(1, canvasWidth), 1 / Math.max(1, canvasHeight),
    grading.exposure_ev, grading.contrast, grading.saturation, grading.vignette_strength,
    grading.tint_rgb[0], grading.tint_rgb[1], grading.tint_rgb[2], grading.chromatic_aberration,
    tr ? screenTransitionKindCode(tr.kind) : 0, tr ? clampUnit(tr.progress, 0) : 0, 0, 0,
    clampUnit(trCol[0], 0), clampUnit(trCol[1], 0), clampUnit(trCol[2], 0), clampUnit(trCol[3], 0),
  ]);
}

function writeInstance(out: Float32Array, index: number, inst: RenderInstance): void {
  const oc = inst.outline_color ?? [0, 0, 0, 0];
  out.set(
    [
      inst.x, inst.y, inst.w, inst.h,
      inst.color[0], inst.color[1], inst.color[2], inst.color[3],
      oc[0], oc[1], oc[2], oc[3],
      shapeCode(inst.shape), inst.emissive ?? 0, inst.corner_radius ?? 0, inst.stroke_width ?? 1,
      inst.hit_flash ?? 0, inst.outline_px ?? 0, inst.dissolve ?? 0, blendModeCode(inst.blend_mode),
      inst.z, 0, 0, 0,
    ],
    index * INSTANCE_FLOATS,
  );
}

/**
 * Pure deterministic packer converting a `RenderScene` JSON payload into tightly aligned
 * `Float32Array` GPU buffers (parallax bands + culled tile chunks + sorted/batched sprites/SDFs + particles).
 */
export function packSceneBuffers(
  scene: RenderScene,
  canvasWidth: number,
  canvasHeight: number,
  overrideExposure?: number,
): PackedSceneBuffers {
  const cam = scene.camera;
  const viewW = Math.max(1, cam.width || scene.viewport_w || canvasWidth);
  const viewH = Math.max(1, cam.height || scene.viewport_h || canvasHeight);
  const zoom = Number.isFinite(cam.zoom) && cam.zoom > 0 ? cam.zoom : 1.0;

  // Deterministic trauma shake offset keyed by tick.
  const shakeAmp = Math.max(0, Math.min(12, cam.shake ?? 0));
  const shakeX = shakeAmp > 0 ? Math.sin(scene.tick * 1.71) * shakeAmp : 0;
  const shakeY = shakeAmp > 0 ? Math.cos(scene.tick * 2.13) * shakeAmp : 0;
  const camX = cam.x + shakeX;
  const camY = cam.y + shakeY;

  const alphaSortable: SortableDrawItem<RenderInstance>[] = [];
  const additiveSortable: SortableDrawItem<RenderInstance>[] = [];

  // 1. Expand parallax hints into subtle wrapping background pillars/bands behind the world.
  for (const layer of scene.parallax) {
    const stepX = 96;
    const parallaxOffsetX = ((camX * layer.scroll_x) % stepX + stepX) % stepX;
    const baseY = camY - viewH * 0.5;
    const bandW = 22 + Math.round(layer.density * 26);
    const startX = camX - viewW * 0.5 - parallaxOffsetX - stepX;
    const count = Math.ceil(viewW / stepX) + 3;
    for (let i = 0; i < count; i += 1) {
      const inst: RenderInstance = {
        shape: 'rect',
        x: startX + i * stepX,
        y: baseY,
        w: bandW,
        h: viewH,
        z: layer.z_depth,
        color: layer.tint,
        blend_mode: 'alpha',
      };
      alphaSortable.push({ key: instanceSortKey(inst), item: inst });
    }
  }

  // 2. Cull and expand tile_chunks against camera viewport bounds.
  const visibleBounds = computeCameraVisibleBounds(camX, camY, viewW, viewH, zoom);
  const tileItems = scene.tile_chunks?.length
    ? expandTileChunksForCamera(scene.tile_chunks, visibleBounds)
    : [];
  for (const tileEntry of tileItems) alphaSortable.push(tileEntry);

  // 3. Main scene instances keyed by RenderSortKey (layer, y_sort_bp, material_id, texture_id, blend_mode).
  for (const inst of scene.instances) {
    const entry: SortableDrawItem<RenderInstance> = { key: instanceSortKey(inst), item: inst };
    if (inst.blend_mode === 'additive') additiveSortable.push(entry);
    else alphaSortable.push(entry);
  }

  // 4. Particles emitted as additive glowing SDF circles.
  for (const p of scene.particles) {
    const lifeRatio = p.max_life > 0 ? Math.max(0, Math.min(1, p.life / p.max_life)) : 1;
    const r = Math.max(0.5, p.size * 0.5 * (0.4 + 0.6 * lifeRatio));
    const inst: RenderInstance = {
      shape: 'circle',
      x: p.x - r,
      y: p.y - r,
      w: r * 2,
      h: r * 2,
      z: 0.9,
      color: [p.color[0], p.color[1], p.color[2], p.color[3] * lifeRatio],
      emissive: p.emissive ?? 1.0,
      blend_mode: 'additive',
    };
    additiveSortable.push({ key: instanceSortKey(inst), item: inst });
  }

  const { batches: alphaBatches, report: alphaReport } = sort_and_batch_draws(alphaSortable);
  const { batches: additiveBatches, report: additiveReport } = sort_and_batch_draws(additiveSortable);

  const alphaList = alphaBatches.flatMap((b) => b.items);
  const additiveList = additiveBatches.flatMap((b) => b.items);
  const sortReport: BatchSortReport = {
    input_count: alphaReport.input_count + additiveReport.input_count,
    batch_count: alphaReport.batch_count + additiveReport.batch_count,
    state_switches_saved: alphaReport.state_switches_saved + additiveReport.state_switches_saved,
  };

  const alphaInstances = new Float32Array(Math.max(1, alphaList.length) * INSTANCE_FLOATS);
  for (let i = 0; i < alphaList.length; i += 1) writeInstance(alphaInstances, i, alphaList[i]!);

  const additiveInstances = new Float32Array(Math.max(1, additiveList.length) * INSTANCE_FLOATS);
  for (let i = 0; i < additiveList.length; i += 1) writeInstance(additiveInstances, i, additiveList[i]!);

  const cameraUniforms = new Float32Array([
    camX, camY, zoom, scene.tick / 60, viewW, viewH, canvasWidth, canvasHeight,
  ]);

  const legacyLights = scene.lights;
  const normalLights = scene.normal_lights ?? [];
  const legacyCount = Math.min(MAX_SCENE_LIGHTS, legacyLights.length);
  const normalCount = Math.min(MAX_SCENE_LIGHTS - legacyCount, normalLights.length);
  const lightCount = legacyCount + normalCount;
  const lightUniforms = new Float32Array(LIGHT_UNIFORM_FLOATS);
  const ambient = scene.postfx.ambient_color;
  const shininess = Math.max(
    1,
    sanitizeFinite(scene.postfx.normal_shininess ?? DEFAULT_NORMAL2D_SHININESS, DEFAULT_NORMAL2D_SHININESS),
  );
  lightUniforms.set([
    ambient[0],
    ambient[1],
    ambient[2],
    scene.postfx.ambient_intensity,
    camX,
    camY,
    viewW,
    viewH,
    lightCount,
    zoom,
    shininess,
  ]);
  for (let i = 0; i < legacyCount; i += 1) {
    const l = legacyLights[i]!;
    lightUniforms.set(
      [l.x, l.y, Math.max(1, l.radius), l.intensity, l.color[0], l.color[1], l.color[2], 48.0, 0, 0, 0, 0],
      12 + i * 12,
    );
  }
  for (let j = 0; j < normalCount; j += 1) {
    const nl = normalLights[j]!;
    lightUniforms.set(
      [
        sanitizeFinite(nl.position[0], 0),
        sanitizeFinite(nl.position[1], 0),
        Math.max(1, sanitizeFinite(nl.radius, 1)),
        Math.max(0, sanitizeFinite(nl.intensity, 0)),
        Math.max(0, sanitizeFinite(nl.color[0], 0)),
        Math.max(0, sanitizeFinite(nl.color[1], 0)),
        Math.max(0, sanitizeFinite(nl.color[2], 0)),
        Math.max(1, sanitizeFinite(nl.height, 48)),
        Math.max(0, sanitizeFinite(nl.specular_strength, 0)),
        1.0,
        0,
        0,
      ],
      12 + (legacyCount + j) * 12,
    );
  }

  const postFxUniforms = packPostFxUniforms(scene, canvasWidth, canvasHeight, overrideExposure);

  return {
    alphaInstances,
    alphaCount: alphaList.length,
    additiveInstances,
    additiveCount: additiveList.length,
    tileInstanceCount: tileItems.length,
    sortReport,
    alphaBatches,
    additiveBatches,
    lightUniforms,
    lightCount,
    normalLightCount: normalCount,
    cameraUniforms,
    postFxUniforms,
  };
}
