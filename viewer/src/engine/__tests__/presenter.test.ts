import { describe, expect, test } from 'bun:test';
import {
  BACKEND_BADGE_LABELS,
  createPresenterChain,
  resolveCandidateOrder,
  type FramePresenter,
} from '../presenter';
import { isWebGpuAvailable, WEBGPU_PRESENTER_WGSL } from '../webgpuPresenter';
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
    expect(WEBGL2_VERTEX_SHADER).toContain('#version 300 es');
    expect(WEBGL2_FRAGMENT_SHADER).toContain('u_exposure');
  });
});
