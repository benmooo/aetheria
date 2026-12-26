/**
 * Zero-dependency WebGPU `<canvas>` presenter supporting:
 * 1. Legacy RGBA8 quad presentation (`presentRgba`).
 * 2. Multi-pass Live WebGPU 2D Scene rendering (`presentScene`) directly on `<canvas>`:
 *    - Pass 1: Instanced WGSL 2D quads/SDFs + material effects (hit-flash, outline, dissolve, blend modes)
 *    - Pass 2: 2D dynamic point lighting accumulation
 *    - Pass 3-5: Half-resolution bloom bright-pass extract + separable Gaussian blur (H/V)
 *    - Pass 6: Composite + vignette + AgX tonemapping + linear-to-sRGB output
 */

export type PresenterBackend = 'webgpu' | 'webgl2' | 'cpu';

export type SceneShapeKind = 'rect' | 'rect_stroke' | 'circle' | 'ring' | 'line';
export type SceneBlendMode = 'alpha' | 'additive' | 'multiply';

export interface RenderCamera {
  x: number;
  y: number;
  zoom: number;
  width: number;
  height: number;
  bounds?: [number, number, number, number];
  shake?: number;
}

export interface ParallaxLayerHint {
  id: string;
  scroll_x: number;
  scroll_y: number;
  z_depth: number;
  tint: [number, number, number, number];
  wrap_x: boolean;
  wrap_y: boolean;
  density: number;
}

export interface RenderInstance {
  shape: SceneShapeKind;
  x: number;
  y: number;
  w: number;
  h: number;
  z: number;
  color: [number, number, number, number];
  emissive?: number;
  corner_radius?: number;
  stroke_width?: number;
  hit_flash?: number;
  outline_px?: number;
  outline_color?: [number, number, number, number];
  dissolve?: number;
  blend_mode?: SceneBlendMode;
  entity_id?: number | null;
}

export interface PointLight2D {
  x: number;
  y: number;
  radius: number;
  color: [number, number, number];
  intensity: number;
}

export interface RenderParticle {
  x: number;
  y: number;
  vx?: number;
  vy?: number;
  size: number;
  life: number;
  max_life: number;
  color: [number, number, number, number];
  emissive?: number;
}

export interface PostFxConfig {
  exposure: number;
  bloom_threshold: number;
  bloom_intensity: number;
  bloom_radius: number;
  ambient_color: [number, number, number];
  ambient_intensity: number;
  vignette: number;
  tonemap?: 'agx' | string;
  hitstop_active?: boolean;
}

export interface RenderScene {
  version: number;
  tick: number;
  viewport_w: number;
  viewport_h: number;
  clear_color: [number, number, number, number];
  camera: RenderCamera;
  parallax: ParallaxLayerHint[];
  instances: RenderInstance[];
  lights: PointLight2D[];
  particles: RenderParticle[];
  postfx: PostFxConfig;
}

export interface PresenterTelemetry {
  lastMode: 'rgba' | 'scene' | 'none';
  lastPassCount: number;
  lastAlphaInstances: number;
  lastAdditiveInstances: number;
  lastLightCount: number;
  frameCount: number;
}

export interface PresenterOptions {
  /** Exposure multiplier applied in the presenter fragment shader (default `1.0`). */
  exposure?: number;
  /** Use nearest-neighbor pixel filtering for crisp 2D art (default `true`). */
  pixelated?: boolean;
}

export interface FramePresenter {
  readonly backend: PresenterBackend;
  readonly badge: string;
  presentRgba(rgba: Uint8Array, width: number, height: number): void;
  presentScene?(scene: RenderScene): void;
  setExposure?(exposure: number): void;
  getTelemetry?(): PresenterTelemetry;
  dispose(): void;
}

/** Minimal structural types for WebGPU so the viewer builds with zero extra npm packages. */
interface GpuLikeAdapter {
  requestDevice(): Promise<GpuLikeDevice | null>;
}

interface GpuLikeDevice {
  queue: {
    writeTexture(
      destination: { texture: GpuLikeTexture },
      data: BufferSource,
      dataLayout: { offset?: number; bytesPerRow: number; rowsPerImage: number },
      size: [number, number, number],
    ): void;
    writeBuffer(buffer: GpuLikeBuffer, bufferOffset: number, data: BufferSource): void;
    submit(commandBuffers: GpuLikeCommandBuffer[]): void;
  };
  createShaderModule(descriptor: { code: string }): GpuLikeShaderModule;
  createBuffer(descriptor: { size: number; usage: number }): GpuLikeBuffer;
  createTexture(descriptor: {
    size: [number, number, number];
    format: string;
    usage: number;
  }): GpuLikeTexture;
  createSampler(descriptor: {
    magFilter: string;
    minFilter: string;
    addressModeU: string;
    addressModeV: string;
  }): GpuLikeSampler;
  createRenderPipeline(descriptor: Record<string, unknown>): GpuLikeRenderPipeline;
  createBindGroup(descriptor: Record<string, unknown>): GpuLikeBindGroup;
  createCommandEncoder(): GpuLikeCommandEncoder;
}

interface GpuLikeShaderModule {}
interface GpuLikeBuffer {
  destroy(): void;
}
interface GpuLikeTexture {
  createView(): GpuLikeTextureView;
  destroy(): void;
}
interface GpuLikeTextureView {}
interface GpuLikeSampler {}
interface GpuLikeRenderPipeline {
  getBindGroupLayout(index: number): unknown;
}
interface GpuLikeBindGroup {}
interface GpuLikeCommandBuffer {}
interface GpuLikeRenderPass {
  setPipeline(pipeline: GpuLikeRenderPipeline): void;
  setBindGroup(index: number, bindGroup: GpuLikeBindGroup): void;
  draw(
    vertexCount: number,
    instanceCount?: number,
    firstVertex?: number,
    firstInstance?: number,
  ): void;
  end(): void;
}
interface GpuLikeCommandEncoder {
  beginRenderPass(descriptor: Record<string, unknown>): GpuLikeRenderPass;
  finish(): GpuLikeCommandBuffer;
}
interface GpuLikeCanvasContext {
  configure(config: { device: GpuLikeDevice; format: string; alphaMode?: string }): void;
  unconfigure?(): void;
  getCurrentTexture(): GpuLikeTexture;
}
interface GpuLikeNavigator {
  gpu?: {
    requestAdapter(options?: { powerPreference?: string }): Promise<GpuLikeAdapter | null>;
    getPreferredCanvasFormat?(): string;
  };
}

// Standard WebGPU bitflag constants (avoiding runtime dependency on @webgpu/types globals).
const GPU_BUFFER_USAGE_UNIFORM = 0x0040;
const GPU_BUFFER_USAGE_STORAGE = 0x0080;
const GPU_BUFFER_USAGE_COPY_DST = 0x0008;
const GPU_TEXTURE_USAGE_COPY_DST = 0x0002;
const GPU_TEXTURE_USAGE_TEXTURE_BINDING = 0x0004;
const GPU_TEXTURE_USAGE_RENDER_ATTACHMENT = 0x0010;

export const MAX_SCENE_LIGHTS = 32;
export const INSTANCE_FLOATS = 24;
export const INSTANCE_BYTE_STRIDE = INSTANCE_FLOATS * 4;
const INITIAL_INSTANCE_CAPACITY = 256;
const LIGHT_UNIFORM_FLOATS = 12 + MAX_SCENE_LIGHTS * 8; // 3 vec4 header + 32 * 2 vec4 lights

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

export interface PackedSceneBuffers {
  alphaInstances: Float32Array<ArrayBuffer>;
  alphaCount: number;
  additiveInstances: Float32Array<ArrayBuffer>;
  additiveCount: number;
  lightUniforms: Float32Array<ArrayBuffer>;
  lightCount: number;
  cameraUniforms: Float32Array<ArrayBuffer>;
  postFxUniforms: Float32Array<ArrayBuffer>;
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

  const lightCount = Math.min(MAX_SCENE_LIGHTS, scene.lights.length);
  const lightUniforms = new Float32Array(LIGHT_UNIFORM_FLOATS);
  const ambient = scene.postfx.ambient_color;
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
  for (let i = 0; i < lightCount; i += 1) {
    const l = scene.lights[i]!;
    const o = 12 + i * 8;
    lightUniforms[o + 0] = l.x;
    lightUniforms[o + 1] = l.y;
    lightUniforms[o + 2] = Math.max(1, l.radius);
    lightUniforms[o + 3] = l.intensity;
    lightUniforms[o + 4] = l.color[0];
    lightUniforms[o + 5] = l.color[1];
    lightUniforms[o + 6] = l.color[2];
    lightUniforms[o + 7] = 1.0;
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
    cameraUniforms,
    postFxUniforms,
  };
}

/** Legacy RGBA8 textured quad shader (preserved for `presentRgba` compatibility). */
export const WEBGPU_PRESENTER_WGSL = /* wgsl */ `
struct Uniforms {
  exposure: f32,
  _pad0: f32,
  _pad1: f32,
  _pad2: f32,
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var positions = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(positions[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var frame_sampler: sampler;
@group(0) @binding(2) var<uniform> uniforms: Uniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let sample = textureSample(frame_tex, frame_sampler, in.uv);
  let scaled = clamp(sample.rgb * uniforms.exposure, vec3<f32>(0.0), vec3<f32>(1.0));
  return vec4<f32>(scaled, sample.a);
}
`;

/** Pass 1: Instanced 2D SDF primitives + hit-flash, outline, noise dissolve, and emissive HDR output. */
export const WEBGPU_SCENE_INSTANCED_WGSL = /* wgsl */ `
struct CameraUniforms {
  cam_pos_zoom_time: vec4<f32>,
  viewport_screen: vec4<f32>,
};

struct SceneInstance {
  rect: vec4<f32>,
  color: vec4<f32>,
  outline_color: vec4<f32>,
  params0: vec4<f32>, // shape, emissive, corner_radius, stroke_width
  params1: vec4<f32>, // hit_flash, outline_px, dissolve, blend_mode
  params2: vec4<f32>, // z, pad, pad, pad
};

@group(0) @binding(0) var<uniform> cam: CameraUniforms;
@group(0) @binding(1) var<storage, read> instances: array<SceneInstance>;

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) local_uv: vec2<f32>,
  @location(1) world_pos: vec2<f32>,
  @location(2) @interpolate(flat) instance_idx: u32,
};

fn world_to_ndc(wp: vec2<f32>) -> vec2<f32> {
  let rel = (wp - cam.cam_pos_zoom_time.xy) * cam.cam_pos_zoom_time.z;
  let half_vp = max(cam.viewport_screen.xy * 0.5, vec2<f32>(1.0));
  return vec2<f32>(rel.x / half_vp.x, -rel.y / half_vp.y);
}

@vertex
fn vs_main(
  @builtin(vertex_index) vid: u32,
  @builtin(instance_index) iid: u32,
) -> VertexOut {
  let inst = instances[iid];
  let shape = i32(round(inst.params0.x));
  let pad = max(inst.params1.y + inst.params0.w, 1.5);

  var min_p: vec2<f32>;
  var max_p: vec2<f32>;
  if (shape == 4) {
    min_p = min(inst.rect.xy, inst.rect.zw) - vec2<f32>(pad);
    max_p = max(inst.rect.xy, inst.rect.zw) + vec2<f32>(pad);
  } else {
    min_p = inst.rect.xy - vec2<f32>(pad);
    max_p = inst.rect.xy + inst.rect.zw + vec2<f32>(pad);
  }

  var corners = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
  );
  let uv = corners[vid];
  let wp = mix(min_p, max_p, uv);
  let ndc = world_to_ndc(wp);

  var out: VertexOut;
  out.position = vec4<f32>(ndc, 0.0, 1.0);
  out.local_uv = uv;
  out.world_pos = wp;
  out.instance_idx = iid;
  return out;
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b + vec2<f32>(r);
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-5), 0.0, 1.0);
  return length(pa - ba * h);
}

fn hash21(p: vec2<f32>) -> f32 {
  let h = dot(p, vec2<f32>(127.1, 311.7));
  return fract(sin(h) * 43758.5453123);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let inst = instances[in.instance_idx];
  let shape = i32(round(inst.params0.x));
  let emissive = max(inst.params0.y, 0.0);
  let corner_r = max(inst.params0.z, 0.0);
  let stroke_w = max(inst.params0.w, 0.5);
  let hit_flash = clamp(inst.params1.x, 0.0, 1.0);
  let outline_px = max(inst.params1.y, 0.0);
  let dissolve = clamp(inst.params1.z, 0.0, 1.0);

  var dist: f32 = 1e6;
  if (shape == 0) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let half_s = max(inst.rect.zw * 0.5, vec2<f32>(0.5));
    dist = sd_round_box(in.world_pos - center, half_s, min(corner_r, min(half_s.x, half_s.y)));
  } else if (shape == 1) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let half_s = max(inst.rect.zw * 0.5, vec2<f32>(0.5));
    dist = abs(sd_round_box(in.world_pos - center, half_s, corner_r)) - stroke_w * 0.5;
  } else if (shape == 2) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let radius = max(min(inst.rect.z, inst.rect.w) * 0.5, 0.5);
    dist = length(in.world_pos - center) - radius;
  } else if (shape == 3) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let radius = max(min(inst.rect.z, inst.rect.w) * 0.5, 0.5);
    dist = abs(length(in.world_pos - center) - radius) - stroke_w * 0.5;
  } else {
    dist = sd_segment(in.world_pos, inst.rect.xy, inst.rect.zw) - stroke_w * 0.5;
  }

  let aa = max(fwidth(dist), 0.75);
  let fill_alpha = 1.0 - smoothstep(-aa, aa, dist);
  let outline_alpha = select(
    0.0,
    (1.0 - smoothstep(-aa, aa, dist - outline_px)) * (1.0 - fill_alpha),
    outline_px > 0.0,
  );

  // Noise dissolve material effect with glowing ember edge.
  var dissolve_edge: f32 = 0.0;
  var dissolve_mask: f32 = 1.0;
  if (dissolve > 0.0) {
    let n = hash21(floor(in.world_pos * 1.5));
    if (n < dissolve) {
      dissolve_mask = 0.0;
    } else if (n < dissolve + 0.08) {
      dissolve_edge = 1.0;
    }
  }

  var rgb = inst.color.rgb * (1.0 + emissive);
  // Hit-flash effect blends toward crisp HDR white.
  rgb = mix(rgb, vec3<f32>(2.4, 2.2, 2.0), hit_flash);
  // Dissolve ember rim.
  rgb = mix(rgb, vec3<f32>(2.6, 0.9, 0.25), dissolve_edge);

  let base_a = inst.color.a * fill_alpha * dissolve_mask;
  let out_a = inst.outline_color.a * outline_alpha * dissolve_mask;
  let total_a = base_a + out_a;
  if (total_a <= 0.002) {
    discard;
  }

  let combined_rgb = (rgb * base_a + inst.outline_color.rgb * out_a) / max(total_a, 1e-4);
  return vec4<f32>(combined_rgb, clamp(total_a, 0.0, 1.0));
}
`;

/** Pass 2: 2D dynamic point lighting accumulation in HDR linear space. */
export const WEBGPU_LIGHTING_WGSL = /* wgsl */ `
struct PointLight {
  pos_radius_intensity: vec4<f32>, // x, y, radius, intensity
  color_pad: vec4<f32>,            // r, g, b, pad
};

struct LightingUniforms {
  ambient: vec4<f32>,     // r, g, b, ambient_intensity
  camera_info: vec4<f32>, // cam_x, cam_y, view_w, view_h
  light_meta: vec4<f32>,  // light_count, zoom, pad, pad
  lights: array<PointLight, 32>,
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> lighting: LightingUniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let base = textureSample(scene_tex, scene_sampler, in.uv);
  let half_vp = lighting.camera_info.zw * 0.5;
  let zoom = max(lighting.light_meta.y, 0.01);
  let world_pos = lighting.camera_info.xy + ((in.uv * 2.0 - vec2<f32>(1.0)) * half_vp) / zoom;

  var light_accum = lighting.ambient.rgb * lighting.ambient.a;
  let count = u32(clamp(lighting.light_meta.x, 0.0, 32.0));
  for (var i: u32 = 0u; i < count; i = i + 1u) {
    let l = lighting.lights[i];
    let radius = max(l.pos_radius_intensity.z, 1.0);
    let dist = length(world_pos - l.pos_radius_intensity.xy);
    let atten = clamp(1.0 - dist / radius, 0.0, 1.0);
    light_accum += l.color_pad.rgb * (atten * atten * l.pos_radius_intensity.w);
  }

  // Preserve bright emissive highlights above 1.0 while modulating diffuse surfaces cleanly.
  let emissive_boost = max(base.rgb - vec3<f32>(0.85), vec3<f32>(0.0));
  let lit = base.rgb * max(light_accum, vec3<f32>(0.22)) + emissive_boost * 0.65;
  return vec4<f32>(lit, base.a);
}
`;

/** Pass 3: Bloom bright-pass threshold extraction. */
export const WEBGPU_BLOOM_EXTRACT_WGSL = /* wgsl */ `
struct PostFxUniforms {
  post0: vec4<f32>, // exposure, bloom_threshold, bloom_intensity, bloom_radius
  post1: vec4<f32>, // vignette, hitstop_active, texel_w, texel_h
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> postfx: PostFxUniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let c = textureSample(src_tex, src_sampler, in.uv).rgb;
  let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
  let thresh = postfx.post0.y;
  let soft = max(0.0, luma - thresh);
  let factor = select(0.0, soft / max(luma, 1e-4), luma > thresh);
  return vec4<f32>(c * factor, 1.0);
}
`;

/** Pass 4 & 5: Separable 5-tap Gaussian blur for bloom ping-pong. */
export const WEBGPU_BLOOM_BLUR_WGSL = /* wgsl */ `
struct BlurUniforms {
  dir_radius: vec4<f32>, // dx, dy, radius, pad
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> blur: BlurUniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let step_uv = blur.dir_radius.xy * blur.dir_radius.z;
  let w0 = 0.227027;
  let w1 = 0.1945946;
  let w2 = 0.1216216;
  let w3 = 0.054054;
  let w4 = 0.016216;

  var sum = textureSample(src_tex, src_sampler, in.uv).rgb * w0;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 1.0).rgb * w1;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 1.0).rgb * w1;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 2.0).rgb * w2;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 2.0).rgb * w2;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 3.0).rgb * w3;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 3.0).rgb * w3;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 4.0).rgb * w4;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 4.0).rgb * w4;
  return vec4<f32>(sum, 1.0);
}
`;

/** Pass 6: Final composite + bloom add + vignette + AgX tonemapping + sRGB output. */
export const WEBGPU_COMPOSITE_AGX_WGSL = /* wgsl */ `
struct PostFxUniforms {
  post0: vec4<f32>, // exposure, bloom_threshold, bloom_intensity, bloom_radius
  post1: vec4<f32>, // vignette, hitstop_active, texel_w, texel_h
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var lit_tex: texture_2d<f32>;
@group(0) @binding(1) var bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var<uniform> postfx: PostFxUniforms;

fn agx_contrast_approx(x: vec3<f32>) -> vec3<f32> {
  let x2 = x * x;
  let x4 = x2 * x2;
  return 15.5 * x4 * x2
    - 40.14 * x4 * x
    + 31.96 * x4
    - 6.868 * x2 * x
    + 0.4298 * x2
    + 0.1191 * x
    - 0.00232;
}

fn tonemap_agx(color_in: vec3<f32>) -> vec3<f32> {
  let agx_in = mat3x3<f32>(
    vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
    vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
    vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
  );
  let agx_out = mat3x3<f32>(
    vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
    vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
    vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
  );
  var val = agx_in * max(color_in, vec3<f32>(0.0));
  let min_ev = -12.47393;
  let max_ev = 4.026069;
  val = clamp(log2(max(val, vec3<f32>(1e-6))), vec3<f32>(min_ev), vec3<f32>(max_ev));
  val = (val - min_ev) / (max_ev - min_ev);
  val = agx_contrast_approx(val);
  return clamp(agx_out * val, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
  return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let lit = textureSample(lit_tex, linear_sampler, in.uv).rgb;
  let bloom = textureSample(bloom_tex, linear_sampler, in.uv).rgb;
  var hdr = (lit + bloom * postfx.post0.z) * postfx.post0.x;

  // Vignette darkening around viewport borders.
  let centered = in.uv - vec2<f32>(0.5);
  let vig = 1.0 - dot(centered, centered) * postfx.post1.x * 1.4;
  hdr *= clamp(vig, 0.25, 1.0);

  // Subtle desaturation pulse when hitstop is active.
  let luma = dot(hdr, vec3<f32>(0.2126, 0.7152, 0.0722));
  hdr = mix(hdr, vec3<f32>(luma) * 1.15, postfx.post1.y * 0.35);

  let mapped = tonemap_agx(hdr);
  return vec4<f32>(linear_to_srgb(mapped), 1.0);
}
`;

export function isWebGpuAvailable(nav?: unknown): boolean {
  const target = (nav ?? (typeof navigator !== 'undefined' ? navigator : undefined)) as
    | GpuLikeNavigator
    | undefined;
  return Boolean(target?.gpu && typeof target.gpu.requestAdapter === 'function');
}

interface ScenePipelineResources {
  alphaPipeline: GpuLikeRenderPipeline;
  additivePipeline: GpuLikeRenderPipeline;
  lightingPipeline: GpuLikeRenderPipeline;
  bloomExtractPipeline: GpuLikeRenderPipeline;
  bloomBlurPipeline: GpuLikeRenderPipeline;
  compositePipeline: GpuLikeRenderPipeline;
  linearSampler: GpuLikeSampler;
  cameraBuffer: GpuLikeBuffer;
  lightingBuffer: GpuLikeBuffer;
  postFxBuffer: GpuLikeBuffer;
  blurHBuffer: GpuLikeBuffer;
  blurVBuffer: GpuLikeBuffer;
  alphaInstanceBuffer: GpuLikeBuffer;
  alphaCapacity: number;
  additiveInstanceBuffer: GpuLikeBuffer;
  additiveCapacity: number;
  hdrSceneTex: GpuLikeTexture;
  litTex: GpuLikeTexture;
  bloomATex: GpuLikeTexture;
  bloomBTex: GpuLikeTexture;
  alphaBindGroup: GpuLikeBindGroup;
  additiveBindGroup: GpuLikeBindGroup;
  lightingBindGroup: GpuLikeBindGroup;
  bloomExtractBindGroup: GpuLikeBindGroup;
  bloomBlurHBindGroup: GpuLikeBindGroup;
  bloomBlurVBindGroup: GpuLikeBindGroup;
  compositeBindGroup: GpuLikeBindGroup;
  targetWidth: number;
  targetHeight: number;
}

export class WebGpuPresenter implements FramePresenter {
  readonly backend = 'webgpu' as const;
  readonly badge = 'WebGPU';

  private readonly canvas: HTMLCanvasElement;
  private readonly context: GpuLikeCanvasContext;
  private readonly device: GpuLikeDevice;
  private readonly format: string;
  private readonly rgbaPipeline: GpuLikeRenderPipeline;
  private readonly rgbaSampler: GpuLikeSampler;
  private readonly uniformBuffer: GpuLikeBuffer;
  private readonly uniformData = new Float32Array(4);
  private texture: GpuLikeTexture;
  private bindGroup: GpuLikeBindGroup;
  private texWidth: number;
  private texHeight: number;
  private exposure: number;
  private sceneRes: ScenePipelineResources | null;
  private disposed = false;
  private telemetry: PresenterTelemetry = {
    lastMode: 'none',
    lastPassCount: 0,
    lastAlphaInstances: 0,
    lastAdditiveInstances: 0,
    lastLightCount: 0,
    frameCount: 0,
  };

  private constructor(
    canvas: HTMLCanvasElement,
    context: GpuLikeCanvasContext,
    device: GpuLikeDevice,
    format: string,
    rgbaPipeline: GpuLikeRenderPipeline,
    rgbaSampler: GpuLikeSampler,
    uniformBuffer: GpuLikeBuffer,
    width: number,
    height: number,
    exposure: number,
    sceneRes: ScenePipelineResources | null,
  ) {
    this.canvas = canvas;
    this.context = context;
    this.device = device;
    this.format = format;
    this.rgbaPipeline = rgbaPipeline;
    this.rgbaSampler = rgbaSampler;
    this.uniformBuffer = uniformBuffer;
    this.texWidth = Math.max(1, width);
    this.texHeight = Math.max(1, height);
    this.exposure = exposure;
    this.sceneRes = sceneRes;
    this.uniformData[0] = exposure;
    this.device.queue.writeBuffer(this.uniformBuffer, 0, this.uniformData);
    this.texture = this.allocateRgbaTexture(this.texWidth, this.texHeight);
    this.bindGroup = this.buildRgbaBindGroup(this.texture);
  }

  static async create(
    canvas: HTMLCanvasElement,
    width: number,
    height: number,
    options: PresenterOptions = {},
  ): Promise<WebGpuPresenter | null> {
    if (!isWebGpuAvailable()) {
      return null;
    }
    const nav = navigator as unknown as GpuLikeNavigator;
    const gpu = nav.gpu;
    if (!gpu) return null;

    const adapter = await gpu.requestAdapter({ powerPreference: 'high-performance' });
    if (!adapter) return null;

    const device = await adapter.requestDevice();
    if (!device) return null;

    const context = canvas.getContext('webgpu') as unknown as GpuLikeCanvasContext | null;
    if (!context) return null;

    const format = gpu.getPreferredCanvasFormat?.() ?? 'bgra8unorm';
    context.configure({ device, format, alphaMode: 'opaque' });

    const safeW = Math.max(1, width);
    const safeH = Math.max(1, height);
    const shaderModule = device.createShaderModule({ code: WEBGPU_PRESENTER_WGSL });
    const filter = options.pixelated === false ? 'linear' : 'nearest';
    const rgbaSampler = device.createSampler({
      magFilter: filter,
      minFilter: filter,
      addressModeU: 'clamp-to-edge',
      addressModeV: 'clamp-to-edge',
    });

    const uniformBuffer = device.createBuffer({
      size: 16,
      usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
    });

    const rgbaPipeline = device.createRenderPipeline({
      layout: 'auto',
      vertex: { module: shaderModule, entryPoint: 'vs_main' },
      fragment: {
        module: shaderModule,
        entryPoint: 'fs_main',
        targets: [{ format }],
      },
      primitive: { topology: 'triangle-list' },
    });

    const sceneRes = WebGpuPresenter.initSceneResources(device, format, safeW, safeH);

    return new WebGpuPresenter(
      canvas,
      context,
      device,
      format,
      rgbaPipeline,
      rgbaSampler,
      uniformBuffer,
      safeW,
      safeH,
      options.exposure ?? 1.0,
      sceneRes,
    );
  }

  private static createRenderTarget(
    device: GpuLikeDevice,
    width: number,
    height: number,
    format = 'rgba16float',
  ): GpuLikeTexture {
    return device.createTexture({
      size: [Math.max(1, width), Math.max(1, height), 1],
      format,
      usage: GPU_TEXTURE_USAGE_RENDER_ATTACHMENT | GPU_TEXTURE_USAGE_TEXTURE_BINDING,
    });
  }

  private static initSceneResources(
    device: GpuLikeDevice,
    swapchainFormat: string,
    width: number,
    height: number,
  ): ScenePipelineResources | null {
    try {
      const sceneModule = device.createShaderModule({ code: WEBGPU_SCENE_INSTANCED_WGSL });
      const lightingModule = device.createShaderModule({ code: WEBGPU_LIGHTING_WGSL });
      const bloomExtractModule = device.createShaderModule({ code: WEBGPU_BLOOM_EXTRACT_WGSL });
      const bloomBlurModule = device.createShaderModule({ code: WEBGPU_BLOOM_BLUR_WGSL });
      const compositeModule = device.createShaderModule({ code: WEBGPU_COMPOSITE_AGX_WGSL });

      const alphaPipeline = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module: sceneModule, entryPoint: 'vs_main' },
        fragment: {
          module: sceneModule,
          entryPoint: 'fs_main',
          targets: [
            {
              format: 'rgba16float',
              blend: {
                color: {
                  srcFactor: 'src-alpha',
                  dstFactor: 'one-minus-src-alpha',
                  operation: 'add',
                },
                alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
              },
            },
          ],
        },
        primitive: { topology: 'triangle-list' },
      });

      const additivePipeline = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module: sceneModule, entryPoint: 'vs_main' },
        fragment: {
          module: sceneModule,
          entryPoint: 'fs_main',
          targets: [
            {
              format: 'rgba16float',
              blend: {
                color: { srcFactor: 'src-alpha', dstFactor: 'one', operation: 'add' },
                alpha: { srcFactor: 'one', dstFactor: 'one', operation: 'add' },
              },
            },
          ],
        },
        primitive: { topology: 'triangle-list' },
      });

      const lightingPipeline = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module: lightingModule, entryPoint: 'vs_main' },
        fragment: {
          module: lightingModule,
          entryPoint: 'fs_main',
          targets: [{ format: 'rgba16float' }],
        },
        primitive: { topology: 'triangle-list' },
      });

      const bloomExtractPipeline = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module: bloomExtractModule, entryPoint: 'vs_main' },
        fragment: {
          module: bloomExtractModule,
          entryPoint: 'fs_main',
          targets: [{ format: 'rgba16float' }],
        },
        primitive: { topology: 'triangle-list' },
      });

      const bloomBlurPipeline = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module: bloomBlurModule, entryPoint: 'vs_main' },
        fragment: {
          module: bloomBlurModule,
          entryPoint: 'fs_main',
          targets: [{ format: 'rgba16float' }],
        },
        primitive: { topology: 'triangle-list' },
      });

      const compositePipeline = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module: compositeModule, entryPoint: 'vs_main' },
        fragment: {
          module: compositeModule,
          entryPoint: 'fs_main',
          targets: [{ format: swapchainFormat }],
        },
        primitive: { topology: 'triangle-list' },
      });

      const linearSampler = device.createSampler({
        magFilter: 'linear',
        minFilter: 'linear',
        addressModeU: 'clamp-to-edge',
        addressModeV: 'clamp-to-edge',
      });

      const cameraBuffer = device.createBuffer({
        size: 32,
        usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
      });
      const lightingBuffer = device.createBuffer({
        size: LIGHT_UNIFORM_FLOATS * 4,
        usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
      });
      const postFxBuffer = device.createBuffer({
        size: 32,
        usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
      });
      const blurHBuffer = device.createBuffer({
        size: 16,
        usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
      });
      const blurVBuffer = device.createBuffer({
        size: 16,
        usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
      });

      const alphaCapacity = INITIAL_INSTANCE_CAPACITY;
      const additiveCapacity = INITIAL_INSTANCE_CAPACITY;
      const alphaInstanceBuffer = device.createBuffer({
        size: alphaCapacity * INSTANCE_BYTE_STRIDE,
        usage: GPU_BUFFER_USAGE_STORAGE | GPU_BUFFER_USAGE_COPY_DST,
      });
      const additiveInstanceBuffer = device.createBuffer({
        size: additiveCapacity * INSTANCE_BYTE_STRIDE,
        usage: GPU_BUFFER_USAGE_STORAGE | GPU_BUFFER_USAGE_COPY_DST,
      });

      const halfW = Math.max(1, Math.floor(width / 2));
      const halfH = Math.max(1, Math.floor(height / 2));
      const hdrSceneTex = WebGpuPresenter.createRenderTarget(device, width, height);
      const litTex = WebGpuPresenter.createRenderTarget(device, width, height);
      const bloomATex = WebGpuPresenter.createRenderTarget(device, halfW, halfH);
      const bloomBTex = WebGpuPresenter.createRenderTarget(device, halfW, halfH);

      const res: ScenePipelineResources = {
        alphaPipeline,
        additivePipeline,
        lightingPipeline,
        bloomExtractPipeline,
        bloomBlurPipeline,
        compositePipeline,
        linearSampler,
        cameraBuffer,
        lightingBuffer,
        postFxBuffer,
        blurHBuffer,
        blurVBuffer,
        alphaInstanceBuffer,
        alphaCapacity,
        additiveInstanceBuffer,
        additiveCapacity,
        hdrSceneTex,
        litTex,
        bloomATex,
        bloomBTex,
        alphaBindGroup: {} as GpuLikeBindGroup,
        additiveBindGroup: {} as GpuLikeBindGroup,
        lightingBindGroup: {} as GpuLikeBindGroup,
        bloomExtractBindGroup: {} as GpuLikeBindGroup,
        bloomBlurHBindGroup: {} as GpuLikeBindGroup,
        bloomBlurVBindGroup: {} as GpuLikeBindGroup,
        compositeBindGroup: {} as GpuLikeBindGroup,
        targetWidth: width,
        targetHeight: height,
      };
      WebGpuPresenter.rebuildSceneBindGroups(device, res);
      return res;
    } catch {
      return null;
    }
  }

  private static rebuildSceneBindGroups(device: GpuLikeDevice, res: ScenePipelineResources): void {
    res.alphaBindGroup = device.createBindGroup({
      layout: res.alphaPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: res.cameraBuffer } },
        { binding: 1, resource: { buffer: res.alphaInstanceBuffer } },
      ],
    });
    res.additiveBindGroup = device.createBindGroup({
      layout: res.additivePipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: res.cameraBuffer } },
        { binding: 1, resource: { buffer: res.additiveInstanceBuffer } },
      ],
    });
    res.lightingBindGroup = device.createBindGroup({
      layout: res.lightingPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: res.hdrSceneTex.createView() },
        { binding: 1, resource: res.linearSampler },
        { binding: 2, resource: { buffer: res.lightingBuffer } },
      ],
    });
    res.bloomExtractBindGroup = device.createBindGroup({
      layout: res.bloomExtractPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: res.litTex.createView() },
        { binding: 1, resource: res.linearSampler },
        { binding: 2, resource: { buffer: res.postFxBuffer } },
      ],
    });
    res.bloomBlurHBindGroup = device.createBindGroup({
      layout: res.bloomBlurPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: res.bloomATex.createView() },
        { binding: 1, resource: res.linearSampler },
        { binding: 2, resource: { buffer: res.blurHBuffer } },
      ],
    });
    res.bloomBlurVBindGroup = device.createBindGroup({
      layout: res.bloomBlurPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: res.bloomBTex.createView() },
        { binding: 1, resource: res.linearSampler },
        { binding: 2, resource: { buffer: res.blurVBuffer } },
      ],
    });
    res.compositeBindGroup = device.createBindGroup({
      layout: res.compositePipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: res.litTex.createView() },
        { binding: 1, resource: res.bloomATex.createView() },
        { binding: 2, resource: res.linearSampler },
        { binding: 3, resource: { buffer: res.postFxBuffer } },
      ],
    });
  }

  private allocateRgbaTexture(width: number, height: number): GpuLikeTexture {
    return this.device.createTexture({
      size: [width, height, 1],
      format: 'rgba8unorm',
      usage: GPU_TEXTURE_USAGE_COPY_DST | GPU_TEXTURE_USAGE_TEXTURE_BINDING,
    });
  }

  private buildRgbaBindGroup(texture: GpuLikeTexture): GpuLikeBindGroup {
    return this.device.createBindGroup({
      layout: this.rgbaPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: texture.createView() },
        { binding: 1, resource: this.rgbaSampler },
        { binding: 2, resource: { buffer: this.uniformBuffer } },
      ],
    });
  }

  private ensureSceneCapacity(
    res: ScenePipelineResources,
    alphaCount: number,
    additiveCount: number,
    width: number,
    height: number,
  ): void {
    let needRebuild = false;
    if (width !== res.targetWidth || height !== res.targetHeight) {
      res.hdrSceneTex.destroy();
      res.litTex.destroy();
      res.bloomATex.destroy();
      res.bloomBTex.destroy();
      const halfW = Math.max(1, Math.floor(width / 2));
      const halfH = Math.max(1, Math.floor(height / 2));
      res.hdrSceneTex = WebGpuPresenter.createRenderTarget(this.device, width, height);
      res.litTex = WebGpuPresenter.createRenderTarget(this.device, width, height);
      res.bloomATex = WebGpuPresenter.createRenderTarget(this.device, halfW, halfH);
      res.bloomBTex = WebGpuPresenter.createRenderTarget(this.device, halfW, halfH);
      res.targetWidth = width;
      res.targetHeight = height;
      needRebuild = true;
    }
    if (alphaCount > res.alphaCapacity) {
      res.alphaInstanceBuffer.destroy();
      res.alphaCapacity = Math.max(alphaCount, res.alphaCapacity * 2);
      res.alphaInstanceBuffer = this.device.createBuffer({
        size: res.alphaCapacity * INSTANCE_BYTE_STRIDE,
        usage: GPU_BUFFER_USAGE_STORAGE | GPU_BUFFER_USAGE_COPY_DST,
      });
      needRebuild = true;
    }
    if (additiveCount > res.additiveCapacity) {
      res.additiveInstanceBuffer.destroy();
      res.additiveCapacity = Math.max(additiveCount, res.additiveCapacity * 2);
      res.additiveInstanceBuffer = this.device.createBuffer({
        size: res.additiveCapacity * INSTANCE_BYTE_STRIDE,
        usage: GPU_BUFFER_USAGE_STORAGE | GPU_BUFFER_USAGE_COPY_DST,
      });
      needRebuild = true;
    }
    if (needRebuild) {
      WebGpuPresenter.rebuildSceneBindGroups(this.device, res);
    }
  }

  setExposure(exposure: number): void {
    if (this.disposed) return;
    this.exposure = Number.isFinite(exposure) && exposure > 0 ? exposure : 1.0;
    this.uniformData[0] = this.exposure;
    this.device.queue.writeBuffer(this.uniformBuffer, 0, this.uniformData);
  }

  getTelemetry(): PresenterTelemetry {
    return { ...this.telemetry };
  }

  /** Multi-pass Live WebGPU 2D scene renderer (instanced SDFs + lights + bloom + AgX tonemapping). */
  presentScene(scene: RenderScene): void {
    if (this.disposed) return;
    if (!this.sceneRes) {
      this.sceneRes = WebGpuPresenter.initSceneResources(
        this.device,
        this.format,
        Math.max(1, scene.viewport_w || this.texWidth),
        Math.max(1, scene.viewport_h || this.texHeight),
      );
      if (!this.sceneRes) return;
    }

    const res = this.sceneRes;
    const width = Math.max(1, scene.viewport_w || this.canvas.width || this.texWidth);
    const height = Math.max(1, scene.viewport_h || this.canvas.height || this.texHeight);
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;

    const packed = packSceneBuffers(scene, width, height, this.exposure);
    this.ensureSceneCapacity(res, packed.alphaCount, packed.additiveCount, width, height);

    const halfW = Math.max(1, Math.floor(width / 2));
    const halfH = Math.max(1, Math.floor(height / 2));
    const bloomRadius = Math.max(0.5, scene.postfx.bloom_radius || 1.25);

    this.device.queue.writeBuffer(res.cameraBuffer, 0, packed.cameraUniforms);
    this.device.queue.writeBuffer(res.lightingBuffer, 0, packed.lightUniforms);
    this.device.queue.writeBuffer(res.postFxBuffer, 0, packed.postFxUniforms);
    this.device.queue.writeBuffer(
      res.blurHBuffer,
      0,
      new Float32Array([1 / halfW, 0, bloomRadius, 0]),
    );
    this.device.queue.writeBuffer(
      res.blurVBuffer,
      0,
      new Float32Array([0, 1 / halfH, bloomRadius, 0]),
    );
    if (packed.alphaCount > 0) {
      this.device.queue.writeBuffer(res.alphaInstanceBuffer, 0, packed.alphaInstances);
    }
    if (packed.additiveCount > 0) {
      this.device.queue.writeBuffer(res.additiveInstanceBuffer, 0, packed.additiveInstances);
    }

    const clear = scene.clear_color;
    const encoder = this.device.createCommandEncoder();
    let passCount = 0;

    // Pass 1: Instanced 2D SDFs + material effects into HDR scene buffer.
    const scenePass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: res.hdrSceneTex.createView(),
          clearValue: { r: clear[0], g: clear[1], b: clear[2], a: 1.0 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    if (packed.alphaCount > 0) {
      scenePass.setPipeline(res.alphaPipeline);
      scenePass.setBindGroup(0, res.alphaBindGroup);
      scenePass.draw(6, packed.alphaCount);
    }
    if (packed.additiveCount > 0) {
      scenePass.setPipeline(res.additivePipeline);
      scenePass.setBindGroup(0, res.additiveBindGroup);
      scenePass.draw(6, packed.additiveCount);
    }
    scenePass.end();
    passCount += 1;

    // Pass 2: 2D dynamic point lighting pass.
    const lightPass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: res.litTex.createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    lightPass.setPipeline(res.lightingPipeline);
    lightPass.setBindGroup(0, res.lightingBindGroup);
    lightPass.draw(3);
    lightPass.end();
    passCount += 1;

    // Pass 3: Bloom bright-pass extract (half-res).
    const extractPass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: res.bloomATex.createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    extractPass.setPipeline(res.bloomExtractPipeline);
    extractPass.setBindGroup(0, res.bloomExtractBindGroup);
    extractPass.draw(3);
    extractPass.end();
    passCount += 1;

    // Pass 4: Bloom Gaussian blur horizontal (bloomA -> bloomB).
    const blurHPass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: res.bloomBTex.createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    blurHPass.setPipeline(res.bloomBlurPipeline);
    blurHPass.setBindGroup(0, res.bloomBlurHBindGroup);
    blurHPass.draw(3);
    blurHPass.end();
    passCount += 1;

    // Pass 5: Bloom Gaussian blur vertical (bloomB -> bloomA).
    const blurVPass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: res.bloomATex.createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    blurVPass.setPipeline(res.bloomBlurPipeline);
    blurVPass.setBindGroup(0, res.bloomBlurVBindGroup);
    blurVPass.draw(3);
    blurVPass.end();
    passCount += 1;

    // Pass 6: Final composite + bloom + vignette + AgX tonemapping onto <canvas>.
    const compositePass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: clear[0], g: clear[1], b: clear[2], a: 1.0 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    compositePass.setPipeline(res.compositePipeline);
    compositePass.setBindGroup(0, res.compositeBindGroup);
    compositePass.draw(3);
    compositePass.end();
    passCount += 1;

    this.device.queue.submit([encoder.finish()]);

    this.telemetry = {
      lastMode: 'scene',
      lastPassCount: passCount,
      lastAlphaInstances: packed.alphaCount,
      lastAdditiveInstances: packed.additiveCount,
      lastLightCount: packed.lightCount,
      frameCount: this.telemetry.frameCount + 1,
    };
  }

  presentRgba(rgba: Uint8Array, width: number, height: number): void {
    if (this.disposed) return;
    const expected = width * height * 4;
    if (width <= 0 || height <= 0 || rgba.byteLength !== expected) return;

    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;

    if (width !== this.texWidth || height !== this.texHeight) {
      this.texture.destroy();
      this.texWidth = width;
      this.texHeight = height;
      this.texture = this.allocateRgbaTexture(width, height);
      this.bindGroup = this.buildRgbaBindGroup(this.texture);
    }

    const upload = rgba.slice();
    this.device.queue.writeTexture(
      { texture: this.texture },
      upload,
      { bytesPerRow: width * 4, rowsPerImage: height },
      [width, height, 1],
    );

    const encoder = this.device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: 0.015, g: 0.027, b: 0.051, a: 1.0 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    pass.setPipeline(this.rgbaPipeline);
    pass.setBindGroup(0, this.bindGroup);
    pass.draw(3);
    pass.end();
    this.device.queue.submit([encoder.finish()]);

    this.telemetry = {
      lastMode: 'rgba',
      lastPassCount: 1,
      lastAlphaInstances: 0,
      lastAdditiveInstances: 0,
      lastLightCount: 0,
      frameCount: this.telemetry.frameCount + 1,
    };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.texture.destroy();
    this.uniformBuffer.destroy();
    if (this.sceneRes) {
      const r = this.sceneRes;
      r.cameraBuffer.destroy();
      r.lightingBuffer.destroy();
      r.postFxBuffer.destroy();
      r.blurHBuffer.destroy();
      r.blurVBuffer.destroy();
      r.alphaInstanceBuffer.destroy();
      r.additiveInstanceBuffer.destroy();
      r.hdrSceneTex.destroy();
      r.litTex.destroy();
      r.bloomATex.destroy();
      r.bloomBTex.destroy();
      this.sceneRes = null;
    }
    this.context.unconfigure?.();
  }
}
