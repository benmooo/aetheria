import { describe, expect, test } from 'bun:test';
import {
  BACKEND_BADGE_LABELS,
  createPresenterChain,
  resolveCandidateOrder,
  type FramePresenter,
  type RenderScene,
} from '../presenter';
import {
  INSTANCE_FLOATS,
  WEBGPU_BLOOM_BLUR_WGSL,
  WEBGPU_BLOOM_EXTRACT_WGSL,
  WEBGPU_COMPOSITE_AGX_WGSL,
  WEBGPU_LIGHTING_WGSL,
  WEBGPU_PRESENTER_WGSL,
  WEBGPU_SCENE_INSTANCED_WGSL,
  WebGpuPresenter,
  isWebGpuAvailable,
  packSceneBuffers,
} from '../webgpuPresenter';
import { POSTFX_UNIFORM_BYTES } from '../webgpuPresenter/types';
import { WEBGL2_FRAGMENT_SHADER, WEBGL2_VERTEX_SHADER } from '../webgl2Presenter';

function fakePresenter(backend: 'webgpu' | 'webgl2' | 'cpu'): FramePresenter & {
  frames: number;
  disposed: boolean;
} {
  return {
    backend,
    badge: BACKEND_BADGE_LABELS[backend],
    frames: 0,
    disposed: false,
    presentRgba() {
      this.frames += 1;
    },
    dispose() {
      this.disposed = true;
    },
  };
}

const dummyCanvas = { width: 0, height: 0, getContext: () => null } as unknown as HTMLCanvasElement;

function makeSampleScene(): RenderScene {
  return {
    version: 1,
    tick: 12,
    viewport_w: 640,
    viewport_h: 360,
    clear_color: [0.06, 0.09, 0.16, 1.0],
    camera: { x: 128, y: 96, zoom: 1.0, width: 320, height: 180, shake: 4.0 },
    parallax: [
      {
        id: 'far_cavern',
        scroll_x: 0.15,
        scroll_y: 0.12,
        z_depth: -2,
        tint: [0.05, 0.08, 0.15, 0.9],
        wrap_x: true,
        wrap_y: true,
        density: 0.35,
      },
    ],
    instances: [
      {
        shape: 'rect',
        x: 64,
        y: 64,
        w: 32,
        h: 32,
        z: 0.0,
        color: [0.2, 0.25, 0.33, 1.0],
        corner_radius: 1,
        outline_px: 1,
        outline_color: [0.05, 0.08, 0.12, 0.9],
        blend_mode: 'alpha',
      },
      {
        shape: 'circle',
        x: 122,
        y: 90,
        w: 12,
        h: 12,
        z: 0.2,
        color: [0.22, 0.74, 0.97, 1.0],
        hit_flash: 0.9,
        dissolve: 0.25,
        outline_px: 1.5,
        outline_color: [1.0, 0.0, 0.5, 1.0],
        blend_mode: 'alpha',
      },
      {
        shape: 'circle',
        x: 150,
        y: 90,
        w: 6,
        h: 6,
        z: 0.3,
        color: [0.98, 0.8, 0.08, 1.0],
        emissive: 1.6,
        blend_mode: 'additive',
      },
    ],
    lights: [
      { x: 128, y: 96, radius: 150, color: [1.0, 0.86, 0.62], intensity: 1.15 },
      { x: 153, y: 93, radius: 48, color: [1.0, 0.82, 0.25], intensity: 0.95 },
    ],
    particles: [
      { x: 140, y: 92, size: 4, life: 0.2, max_life: 0.4, color: [1, 0.8, 0.2, 1], emissive: 1.4 },
    ],
    postfx: {
      exposure: 1.08,
      bloom_threshold: 0.85,
      bloom_intensity: 0.42,
      bloom_radius: 1.25,
      ambient_color: [0.18, 0.24, 0.38],
      ambient_intensity: 0.42,
      vignette: 0.28,
      tonemap: 'agx',
      hitstop_active: true,
    },
  };
}

describe('presenter fallback chain (WebGPU -> WebGL2 -> Tier-1 CPU)', () => {
  test('prefers WebGPU when available', async () => {
    const gpu = fakePresenter('webgpu');
    const gl = fakePresenter('webgl2');
    const cpu = fakePresenter('cpu');

    const res = await createPresenterChain(dummyCanvas, 480, 320, {
      factories: {
        webgpu: async () => gpu,
        webgl2: () => gl,
        cpu: () => cpu,
      },
    });

    expect(res.backend).toBe('webgpu');
    expect(res.badge).toBe('WebGPU');
    expect(res.attempted).toEqual(['webgpu']);
    expect(res.fallbackReasons).toEqual([]);
  });

  test('falls back to WebGL2 when WebGPU is unavailable or throws', async () => {
    const gl = fakePresenter('webgl2');
    const cpu = fakePresenter('cpu');

    const res = await createPresenterChain(dummyCanvas, 480, 320, {
      factories: {
        webgpu: async () => {
          throw new Error('no adapter');
        },
        webgl2: () => gl,
        cpu: () => cpu,
      },
    });

    expect(res.backend).toBe('webgl2');
    expect(res.badge).toBe('WebGL2');
    expect(res.attempted).toEqual(['webgpu', 'webgl2']);
    expect(res.fallbackReasons).toEqual(['webgpu: no adapter']);
  });

  test('falls back to Tier-1 CPU when WebGPU and WebGL2 both fail', async () => {
    const cpu = fakePresenter('cpu');

    const res = await createPresenterChain(dummyCanvas, 480, 320, {
      factories: {
        webgpu: async () => null,
        webgl2: () => {
          throw new Error('shader compile failed');
        },
        cpu: () => cpu,
      },
    });

    expect(res.backend).toBe('cpu');
    expect(res.badge).toBe('Tier-1 CPU');
    expect(res.attempted).toEqual(['webgpu', 'webgl2', 'cpu']);
    expect(res.fallbackReasons).toEqual([
      'webgpu: unavailable',
      'webgl2: shader compile failed',
    ]);
  });

  test('returns safe null CPU presenter when even 2D canvas fails', async () => {
    const res = await createPresenterChain(dummyCanvas, 64, 64, {
      factories: {
        webgpu: async () => null,
        webgl2: () => null,
        cpu: () => null,
      },
    });

    expect(res.backend).toBe('cpu');
    expect(res.badge).toBe('Tier-1 CPU');
    expect(() => res.presenter.presentRgba(new Uint8Array(64 * 64 * 4), 64, 64)).not.toThrow();
    expect(() => res.presenter.presentScene?.(makeSampleScene())).not.toThrow();
    expect(() => res.presenter.dispose()).not.toThrow();
  });

  test('respects manual backend preference order', async () => {
    expect(resolveCandidateOrder('auto')).toEqual(['webgpu', 'webgl2', 'cpu']);
    expect(resolveCandidateOrder('webgl2')).toEqual(['webgl2', 'cpu']);
    expect(resolveCandidateOrder('cpu')).toEqual(['cpu']);

    const gpu = fakePresenter('webgpu');
    const cpu = fakePresenter('cpu');
    const res = await createPresenterChain(dummyCanvas, 64, 64, {
      preference: 'cpu',
      factories: {
        webgpu: async () => gpu,
        webgl2: () => null,
        cpu: () => cpu,
      },
    });
    expect(res.backend).toBe('cpu');
    expect(res.attempted).toEqual(['cpu']);
  });

  test('detects WebGPU availability safely and ships valid WGSL/GLSL shaders', () => {
    expect(isWebGpuAvailable({})).toBe(false);
    expect(isWebGpuAvailable({ gpu: { requestAdapter: async () => null } })).toBe(true);
    expect(WEBGPU_PRESENTER_WGSL).toContain('fn vs_main');
    expect(WEBGPU_PRESENTER_WGSL).toContain('fn fs_main');
    expect(WEBGPU_SCENE_INSTANCED_WGSL).toContain('hit_flash');
    expect(WEBGPU_SCENE_INSTANCED_WGSL).toContain('outline_px');
    expect(WEBGPU_SCENE_INSTANCED_WGSL).toContain('dissolve');
    expect(WEBGPU_LIGHTING_WGSL).toContain('PointLight');
    expect(WEBGPU_BLOOM_EXTRACT_WGSL).toContain('bloom');
    expect(WEBGPU_BLOOM_EXTRACT_WGSL).toContain('grade0');
    expect(WEBGPU_BLOOM_BLUR_WGSL).toContain('step_uv');
    expect(WEBGPU_COMPOSITE_AGX_WGSL).toContain('tonemap_agx');
    expect(WEBGPU_COMPOSITE_AGX_WGSL).toContain('apply_color_grading');
    expect(WEBGPU_COMPOSITE_AGX_WGSL).toContain('eval_transition_alpha');
    expect(WEBGPU_COMPOSITE_AGX_WGSL).toContain('transition_color');
    expect(WEBGL2_VERTEX_SHADER).toContain('#version 300 es');
    expect(WEBGL2_FRAGMENT_SHADER).toContain('u_exposure');
  });
});

describe('WebGpuPresenter multi-pass Live 2D Scene pipeline', () => {
  test('packSceneBuffers separates alpha/additive instances and packs material effects & lights', () => {
    const scene = makeSampleScene();
    const packed = packSceneBuffers(scene, 640, 360);

    // Parallax layer expands into background rects + 2 alpha instances.
    expect(packed.alphaCount).toBeGreaterThan(2);
    // 1 additive projectile + 1 particle.
    expect(packed.additiveCount).toBe(2);
    expect(packed.lightCount).toBe(2);
    expect(packed.lightUniforms[8]).toBe(2);
    expect(packed.postFxUniforms[5]).toBe(1.0); // hitstop active

    // Last alpha instance is the player circle with hit_flash=0.9, outline_px=1.5, dissolve=0.25.
    const lastIdx = (packed.alphaCount - 1) * INSTANCE_FLOATS;
    expect(packed.alphaInstances[lastIdx + 12]).toBe(2); // circle shape code
    expect(packed.alphaInstances[lastIdx + 16]).toBeCloseTo(0.9, 5);
    expect(packed.alphaInstances[lastIdx + 17]).toBeCloseTo(1.5, 5);
    expect(packed.alphaInstances[lastIdx + 18]).toBeCloseTo(0.25, 5);
  });

  test('executes all 6 WGSL render passes and supports legacy presentRgba + clean dispose', async () => {
    let shadersCompiled = 0;
    let pipelinesCreated = 0;
    let submitted = 0;
    let passCount = 0;
    let buffersDestroyed = 0;
    let texturesDestroyed = 0;
    const bufferSizes: number[] = [];
    const writePayloads: Float32Array[] = [];
    const drawCalls: Array<{ vertices: number; instances?: number }> = [];

    const makeTex = () => ({
      createView: () => ({}),
      destroy: () => {
        texturesDestroyed += 1;
      },
    });
    const makeBuf = (desc?: { size: number }) => {
      if (desc) bufferSizes.push(desc.size);
      return {
        destroy: () => {
          buffersDestroyed += 1;
        },
      };
    };

    const mockDevice = {
      queue: {
        writeTexture: () => {},
        writeBuffer: (_buf: unknown, _off: number, data: ArrayBufferView) => {
          if (data instanceof Float32Array) {
            writePayloads.push(new Float32Array(data));
          }
        },
        submit: () => {
          submitted += 1;
        },
      },
      createShaderModule: () => {
        shadersCompiled += 1;
        return {};
      },
      createBuffer: makeBuf,
      createTexture: makeTex,
      createSampler: () => ({}),
      createRenderPipeline: () => {
        pipelinesCreated += 1;
        return { getBindGroupLayout: () => ({}) };
      },
      createBindGroup: () => ({}),
      createCommandEncoder: () => ({
        beginRenderPass: () => {
          passCount += 1;
          return {
            setPipeline: () => {},
            setBindGroup: () => {},
            draw: (vertices: number, instances?: number) => {
              drawCalls.push({ vertices, instances });
            },
            end: () => {},
          };
        },
        finish: () => ({}),
      }),
    };

    const mockContext = {
      configure: () => {},
      unconfigure: () => {},
      getCurrentTexture: makeTex,
    };

    const prevNav = (globalThis as { navigator?: unknown }).navigator;
    (globalThis as { navigator?: unknown }).navigator = {
      gpu: {
        requestAdapter: async () => ({
          requestDevice: async () => mockDevice,
        }),
        getPreferredCanvasFormat: () => 'bgra8unorm',
      },
    };

    try {
      const mockCanvas = {
        width: 640,
        height: 360,
        getContext: (type: string) => (type === 'webgpu' ? mockContext : null),
      } as unknown as HTMLCanvasElement;

      const presenter = await WebGpuPresenter.create(mockCanvas, 640, 360, { exposure: 1.1 });
      expect(presenter).not.toBeNull();
      expect(shadersCompiled).toBe(6); // 1 RGBA + 5 multi-pass scene WGSL modules
      expect(pipelinesCreated).toBe(7); // 1 RGBA + 2 scene blend + light + extract + blur + composite
      expect(bufferSizes).toContain(POSTFX_UNIFORM_BYTES);

      const scene = makeSampleScene();
      scene.color_grading = {
        exposure_ev: 0.75,
        contrast: 1.15,
        saturation: 0.9,
        tint_rgb: [1.05, 1.0, 0.95],
        vignette_strength: 0.25,
        chromatic_aberration: 0.015,
      };
      scene.transition = {
        kind: 'wipe_left',
        progress: 0.4,
        color_rgba: [0, 0, 0, 1],
      };
      scene.tile_chunks = [
        {
          chunk_x: 0,
          chunk_y: 0,
          chunk_cols: 8,
          chunk_rows: 8,
          tile_size: [16, 16],
          cells: [
            { col: 2, row: 3, tile_id: 1, atlas_id: 1, layer: 0, uv_rect: [0, 0, 0.5, 0.5] },
          ],
        },
        {
          chunk_x: 50,
          chunk_y: 50,
          chunk_cols: 8,
          chunk_rows: 8,
          tile_size: [16, 16],
          cells: [
            { col: 0, row: 0, tile_id: 2, atlas_id: 1, layer: 0, uv_rect: [0, 0, 0.5, 0.5] },
          ],
        },
      ];
      presenter!.presentScene(scene);

      expect(submitted).toBe(1);
      expect(passCount).toBe(6); // scene + lighting + bloom extract + blurH + blurV + AgX composite
      expect(drawCalls[0]?.vertices).toBe(6); // alpha instanced quad SDFs
      expect(drawCalls[0]?.instances).toBeGreaterThan(2);
      expect(drawCalls[1]?.vertices).toBe(6); // additive instanced quad SDFs
      expect(drawCalls[1]?.instances).toBe(2);

      const postFxUpload = writePayloads.find((p) => p.length === 24 && Math.abs(p[8]! - 0.75) < 1e-5);
      expect(postFxUpload).toBeDefined();
      expect(postFxUpload!.byteLength).toBe(POSTFX_UNIFORM_BYTES);
      expect(postFxUpload![15]).toBeCloseTo(0.015, 5);
      expect(postFxUpload![16]).toBe(1); // wipe_left
      expect(postFxUpload![17]).toBeCloseTo(0.4, 5);

      const telemetry = presenter!.getTelemetry();
      expect(telemetry.lastMode).toBe('scene');
      expect(telemetry.lastPassCount).toBe(6);
      expect(telemetry.lastLightCount).toBe(2);
      expect(telemetry.lastTileCount).toBe(1); // off-screen chunk (50, 50) culled
      expect(telemetry.lastBatchCount).toBeGreaterThanOrEqual(1);
      expect(telemetry.frameCount).toBe(1);

      // Legacy RGBA path still works seamlessly.
      presenter!.presentRgba(new Uint8Array(64 * 64 * 4), 64, 64);
      expect(submitted).toBe(2);
      expect(presenter!.getTelemetry().lastMode).toBe('rgba');

      // Dispose releases GPU resources cleanly.
      presenter!.dispose();
      expect(buffersDestroyed).toBeGreaterThanOrEqual(8);
      expect(texturesDestroyed).toBeGreaterThanOrEqual(5);
    } finally {
      (globalThis as { navigator?: unknown }).navigator = prevNav;
    }
  });
});
