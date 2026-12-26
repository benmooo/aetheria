/**
 * Zero-dependency WebGPU `<canvas>` presenter supporting:
 * 1. Legacy RGBA8 quad presentation (`presentRgba`).
 * 2. Multi-pass Live WebGPU 2D Scene rendering (`presentScene`) directly on `<canvas>`:
 *    - Pass 1: Instanced WGSL 2D quads/SDFs + material effects (hit-flash, outline, dissolve, blend modes)
 *    - Pass 2: 2D dynamic point lighting accumulation
 *    - Pass 3-5: Half-resolution bloom bright-pass extract + separable Gaussian blur (H/V)
 *    - Pass 6: Composite + vignette + AgX tonemapping + linear-to-sRGB output
 */

export {
  INSTANCE_BYTE_STRIDE,
  INSTANCE_FLOATS,
  LIGHT_UNIFORM_FLOATS,
  MAX_SCENE_LIGHTS,
  type FramePresenter,
  type NormalLightEval,
  type NormalPointLight2D,
  type PackedSceneBuffers,
  type ParallaxLayerHint,
  type PointLight2D,
  type PostFxConfig,
  type PresenterBackend,
  type PresenterOptions,
  type PresenterTelemetry,
  type RenderCamera,
  type RenderInstance,
  type RenderParticle,
  type RenderScene,
  type SceneBlendMode,
  type SceneShapeKind,
} from './webgpuPresenter/types';

export {
  DEFAULT_NORMAL2D_SHININESS,
  evaluateNormalLighting2D,
  evaluateNormalPointLight2D,
  normalizeNormal3,
  packSceneBuffers,
} from './webgpuPresenter/packScene';

export {
  WEBGPU_BLOOM_BLUR_WGSL,
  WEBGPU_BLOOM_EXTRACT_WGSL,
  WEBGPU_COMPOSITE_AGX_WGSL,
  WEBGPU_LIGHTING_WGSL,
  WEBGPU_PRESENTER_WGSL,
  WEBGPU_SCENE_INSTANCED_WGSL,
} from './webgpuPresenter/shaders';

export { WebGpuPresenter, isWebGpuAvailable } from './webgpuPresenter/presenter';
