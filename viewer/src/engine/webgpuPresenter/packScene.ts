import {
  INSTANCE_FLOATS,
  LIGHT_UNIFORM_FLOATS,
  MAX_SCENE_LIGHTS,
  type NormalLightEval,
  type NormalPointLight2D,
  type PackedSceneBuffers,
  type RenderInstance,
  type RenderScene,
  type SceneBlendMode,
  type SceneShapeKind,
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

function shapeCode(shape: SceneShapeKind): number {
  switch (shape) {
    case 'rect':
      return 0;
    case 'rect_stroke':
      return 1;
    case 'circle':
      return 2;
    case 'ring':
      return 3;
    case 'line':
      return 4;
    default:
      return 0;
  }
}

function blendModeCode(mode: SceneBlendMode | undefined): number {
  switch (mode) {
    case 'additive':
      return 1;
    case 'multiply':
      return 2;
    case 'alpha':
    default:
      return 0;
  }
}

function writeInstance(
  out: Float32Array,
  index: number,
  inst: RenderInstance,
): void {
  const o = index * INSTANCE_FLOATS;
  out[o + 0] = inst.x;
  out[o + 1] = inst.y;
  out[o + 2] = inst.w;
  out[o + 3] = inst.h;
  out[o + 4] = inst.color[0];
  out[o + 5] = inst.color[1];
  out[o + 6] = inst.color[2];
  out[o + 7] = inst.color[3];
  const oc = inst.outline_color ?? [0, 0, 0, 0];
  out[o + 8] = oc[0];
  out[o + 9] = oc[1];
  out[o + 10] = oc[2];
  out[o + 11] = oc[3];
  out[o + 12] = shapeCode(inst.shape);
  out[o + 13] = inst.emissive ?? 0;
  out[o + 14] = inst.corner_radius ?? 0;
  out[o + 15] = inst.stroke_width ?? 1;
  out[o + 16] = inst.hit_flash ?? 0;
  out[o + 17] = inst.outline_px ?? 0;
  out[o + 18] = inst.dissolve ?? 0;
  out[o + 19] = blendModeCode(inst.blend_mode);
  out[o + 20] = inst.z;
  out[o + 21] = 0;
  out[o + 22] = 0;
  out[o + 23] = 0;
}

/**
 * Pure deterministic packer converting a `RenderScene` JSON payload into tightly aligned
 * `Float32Array` GPU buffers (parallax bands + sprites/SDFs + particles split by blend mode).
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

  const alphaList: RenderInstance[] = [];
  const additiveList: RenderInstance[] = [];

  // 1. Expand parallax hints into subtle wrapping background pillars/bands behind the world.
  for (const layer of scene.parallax) {
    const stepX = 96;
    const parallaxOffsetX = ((camX * layer.scroll_x) % stepX + stepX) % stepX;
    const baseY = camY - viewH * 0.5;
    const bandW = 22 + Math.round(layer.density * 26);
    const startX = camX - viewW * 0.5 - parallaxOffsetX - stepX;
    const count = Math.ceil(viewW / stepX) + 3;
    for (let i = 0; i < count; i += 1) {
      const px = startX + i * stepX;
      alphaList.push({
        shape: 'rect',
        x: px,
        y: baseY,
        w: bandW,
        h: viewH,
        z: layer.z_depth,
        color: layer.tint,
        emissive: 0,
        corner_radius: 0,
        stroke_width: 0,
        hit_flash: 0,
        outline_px: 0,
        dissolve: 0,
        blend_mode: 'alpha',
      });
    }
  }

  // 2. Main scene instances sorted by z order.
  const sorted = [...scene.instances].sort((a, b) => a.z - b.z);
  for (const inst of sorted) {
    if (inst.blend_mode === 'additive') {
      additiveList.push(inst);
    } else {
      alphaList.push(inst);
    }
  }

  // 3. Particles emitted as additive glowing SDF circles.
  for (const p of scene.particles) {
    const lifeRatio = p.max_life > 0 ? Math.max(0, Math.min(1, p.life / p.max_life)) : 1;
    const r = Math.max(0.5, p.size * 0.5 * (0.4 + 0.6 * lifeRatio));
    additiveList.push({
      shape: 'circle',
      x: p.x - r,
      y: p.y - r,
      w: r * 2,
      h: r * 2,
      z: 0.9,
      color: [p.color[0], p.color[1], p.color[2], p.color[3] * lifeRatio],
      emissive: p.emissive ?? 1.0,
      corner_radius: 0,
      stroke_width: 0,
      hit_flash: 0,
      outline_px: 0,
      dissolve: 0,
      blend_mode: 'additive',
    });
  }

  const alphaInstances = new Float32Array(Math.max(1, alphaList.length) * INSTANCE_FLOATS);
  for (let i = 0; i < alphaList.length; i += 1) {
    writeInstance(alphaInstances, i, alphaList[i]!);
  }

  const additiveInstances = new Float32Array(Math.max(1, additiveList.length) * INSTANCE_FLOATS);
  for (let i = 0; i < additiveList.length; i += 1) {
    writeInstance(additiveInstances, i, additiveList[i]!);
  }

  const cameraUniforms = new Float32Array([
    camX,
    camY,
    zoom,
    scene.tick / 60,
    viewW,
    viewH,
    canvasWidth,
    canvasHeight,
  ]);

  const legacyLights = scene.lights;
  const normalLights = scene.normal_lights ?? [];
  const legacyCount = Math.min(MAX_SCENE_LIGHTS, legacyLights.length);
  const normalCount = Math.min(MAX_SCENE_LIGHTS - legacyCount, normalLights.length);
  const lightCount = legacyCount + normalCount;
  const lightUniforms = new Float32Array(LIGHT_UNIFORM_FLOATS);
  const ambient = scene.postfx.ambient_color;
  const shininess = Math.max(1, sanitizeFinite(scene.postfx.normal_shininess ?? DEFAULT_NORMAL2D_SHININESS, DEFAULT_NORMAL2D_SHININESS));
  lightUniforms[0] = ambient[0];
  lightUniforms[1] = ambient[1];
  lightUniforms[2] = ambient[2];
  lightUniforms[3] = scene.postfx.ambient_intensity;
  lightUniforms[4] = camX;
  lightUniforms[5] = camY;
  lightUniforms[6] = viewW;
  lightUniforms[7] = viewH;
  lightUniforms[8] = lightCount;
  lightUniforms[9] = zoom;
  lightUniforms[10] = shininess;
  for (let i = 0; i < legacyCount; i += 1) {
    const l = legacyLights[i]!;
    const o = 12 + i * 12;
    lightUniforms[o + 0] = l.x;
    lightUniforms[o + 1] = l.y;
    lightUniforms[o + 2] = Math.max(1, l.radius);
    lightUniforms[o + 3] = l.intensity;
    lightUniforms[o + 4] = l.color[0];
    lightUniforms[o + 5] = l.color[1];
    lightUniforms[o + 6] = l.color[2];
    lightUniforms[o + 7] = 48.0;
    lightUniforms[o + 8] = 0.0;
    lightUniforms[o + 9] = 0.0;
    lightUniforms[o + 10] = 0.0;
    lightUniforms[o + 11] = 0.0;
  }
  for (let j = 0; j < normalCount; j += 1) {
    const nl = normalLights[j]!;
    const o = 12 + (legacyCount + j) * 12;
    lightUniforms[o + 0] = sanitizeFinite(nl.position[0], 0);
    lightUniforms[o + 1] = sanitizeFinite(nl.position[1], 0);
    lightUniforms[o + 2] = Math.max(1, sanitizeFinite(nl.radius, 1));
    lightUniforms[o + 3] = Math.max(0, sanitizeFinite(nl.intensity, 0));
    lightUniforms[o + 4] = Math.max(0, sanitizeFinite(nl.color[0], 0));
    lightUniforms[o + 5] = Math.max(0, sanitizeFinite(nl.color[1], 0));
    lightUniforms[o + 6] = Math.max(0, sanitizeFinite(nl.color[2], 0));
    lightUniforms[o + 7] = Math.max(1, sanitizeFinite(nl.height, 48));
    lightUniforms[o + 8] = Math.max(0, sanitizeFinite(nl.specular_strength, 0));
    lightUniforms[o + 9] = 1.0;
    lightUniforms[o + 10] = 0.0;
    lightUniforms[o + 11] = 0.0;
  }

  const exposure =
    overrideExposure !== undefined && Number.isFinite(overrideExposure) && overrideExposure > 0
      ? overrideExposure
      : scene.postfx.exposure;
  const postFxUniforms = new Float32Array([
    exposure,
    scene.postfx.bloom_threshold,
    scene.postfx.bloom_intensity,
    scene.postfx.bloom_radius,
    scene.postfx.vignette,
    scene.postfx.hitstop_active ? 1.0 : 0.0,
    1 / Math.max(1, canvasWidth),
    1 / Math.max(1, canvasHeight),
  ]);

  return {
    alphaInstances,
    alphaCount: alphaList.length,
    additiveInstances,
    additiveCount: additiveList.length,
    lightUniforms,
    lightCount,
    normalLightCount: normalCount,
    cameraUniforms,
    postFxUniforms,
  };
}
