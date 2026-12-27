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
  layer?: number;
  material_id?: number;
  texture_id?: number;
}

export interface TileCell {
  col: number;
  row: number;
  tile_id: number;
  atlas_id: number;
  layer: number;
  uv_rect: [number, number, number, number];
  tint?: [number, number, number, number];
  flip_x?: boolean;
  flip_y?: boolean;
}

export interface TileChunk {
  chunk_x: number;
  chunk_y: number;
  chunk_cols: number;
  chunk_rows: number;
  tile_size: [number, number];
  cells: TileCell[];
}

export interface RenderSortKey {
  layer: number;
  y_sort_bp: number;
  material_id: number;
  texture_id: number;
  blend_mode: number;
}

export interface SortableDrawItem<T> {
  key: RenderSortKey;
  item: T;
}

export interface DrawBatch<T> {
  material_id: number;
  texture_id: number;
  blend_mode: number;
  layer: number;
  items: T[];
}

export interface BatchSortReport {
  input_count: number;
  batch_count: number;
  state_switches_saved: number;
}

export interface PointLight2D {
  x: number;
  y: number;
  radius: number;
  color: [number, number, number];
  intensity: number;
}

export interface NormalPointLight2D {
  position: [number, number];
  height: number;
  color: [number, number, number];
  intensity: number;
  radius: number;
  specular_strength: number;
}

export interface NormalLightEval {
  diffuse: [number, number, number];
  specular: [number, number, number];
  attenuation: number;
  ndotl: number;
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
  normal_shininess?: number;
}

import type { ColorGradingConfig, ScreenTransition } from './grading';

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
  normal_lights?: NormalPointLight2D[];
  particles: RenderParticle[];
  postfx: PostFxConfig;
  color_grading?: ColorGradingConfig;
  transition?: ScreenTransition;
  tile_chunks?: TileChunk[];
}

export interface PresenterTelemetry {
  lastMode: 'rgba' | 'scene' | 'none';
  lastPassCount: number;
  lastAlphaInstances: number;
  lastAdditiveInstances: number;
  lastLightCount: number;
  lastNormalLightCount?: number;
  lastTileCount?: number;
  lastBatchCount?: number;
  lastStateSwitchesSaved?: number;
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

export interface PackedSceneBuffers {
  alphaInstances: Float32Array<ArrayBuffer>;
  alphaCount: number;
  additiveInstances: Float32Array<ArrayBuffer>;
  additiveCount: number;
  tileInstanceCount: number;
  sortReport: BatchSortReport;
  alphaBatches: DrawBatch<RenderInstance>[];
  additiveBatches: DrawBatch<RenderInstance>[];
  lightUniforms: Float32Array<ArrayBuffer>;
  lightCount: number;
  normalLightCount: number;
  cameraUniforms: Float32Array<ArrayBuffer>;
  postFxUniforms: Float32Array<ArrayBuffer>;
}

/** Minimal structural types for WebGPU so the viewer builds with zero extra npm packages. */
export interface GpuLikeAdapter {
  requestDevice(): Promise<GpuLikeDevice | null>;
}

export interface GpuLikeDevice {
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

export interface GpuLikeShaderModule {}
export interface GpuLikeBuffer {
  destroy(): void;
}
export interface GpuLikeTexture {
  createView(): GpuLikeTextureView;
  destroy(): void;
}
export interface GpuLikeTextureView {}
export interface GpuLikeSampler {}
export interface GpuLikeRenderPipeline {
  getBindGroupLayout(index: number): unknown;
}
export interface GpuLikeBindGroup {}
export interface GpuLikeCommandBuffer {}
export interface GpuLikeRenderPass {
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
export interface GpuLikeCommandEncoder {
  beginRenderPass(descriptor: Record<string, unknown>): GpuLikeRenderPass;
  finish(): GpuLikeCommandBuffer;
}
export interface GpuLikeCanvasContext {
  configure(config: { device: GpuLikeDevice; format: string; alphaMode?: string }): void;
  unconfigure?(): void;
  getCurrentTexture(): GpuLikeTexture;
}
export interface GpuLikeNavigator {
  gpu?: {
    requestAdapter(options?: { powerPreference?: string }): Promise<GpuLikeAdapter | null>;
    getPreferredCanvasFormat?(): string;
  };
}

export interface ScenePipelineResources {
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

// Standard WebGPU bitflag constants (avoiding runtime dependency on @webgpu/types globals).
export const GPU_BUFFER_USAGE_UNIFORM = 0x0040;
export const GPU_BUFFER_USAGE_STORAGE = 0x0080;
export const GPU_BUFFER_USAGE_COPY_DST = 0x0008;
export const GPU_TEXTURE_USAGE_COPY_DST = 0x0002;
export const GPU_TEXTURE_USAGE_TEXTURE_BINDING = 0x0004;
export const GPU_TEXTURE_USAGE_RENDER_ATTACHMENT = 0x0010;

export const MAX_SCENE_LIGHTS = 32;
export const INSTANCE_FLOATS = 24;
export const INSTANCE_BYTE_STRIDE = INSTANCE_FLOATS * 4;
export const INITIAL_INSTANCE_CAPACITY = 256;
export const LIGHT_UNIFORM_FLOATS = 12 + MAX_SCENE_LIGHTS * 12; // 3 vec4 header + 32 * 3 vec4 lights
export const POSTFX_UNIFORM_FLOATS = 24; // 6 vec4<f32> = 96 bytes (16-byte aligned WGSL)
export const POSTFX_UNIFORM_BYTES = POSTFX_UNIFORM_FLOATS * 4;

export {
  DEFAULT_COLOR_GRADING,
  applyColorGradingRgb,
  evaluateScreenTransitionAlpha,
  sanitizeColorGrading,
  type ColorGradingConfig,
  type ScreenTransition,
  type ScreenTransitionKind,
} from './grading';
