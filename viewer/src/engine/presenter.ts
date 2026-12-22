/** Runtime GPU presentation selector implementing ADR-0009's `WebGPU -> WebGL2 -> Tier-1 CPU` fallback chain. */

import { WebGl2Presenter } from './webgl2Presenter';
import {
  WebGpuPresenter,
  type FramePresenter,
  type PresenterBackend,
  type PresenterOptions,
} from './webgpuPresenter';

export type { FramePresenter, PresenterBackend, PresenterOptions };
export type PresenterPreference = 'auto' | PresenterBackend;

export const BACKEND_BADGE_LABELS: Record<PresenterBackend, string> = {
  webgpu: 'WebGPU',
  webgl2: 'WebGL2',
  cpu: 'Tier-1 CPU',
};

export interface PresenterSelectionResult {
  presenter: FramePresenter;
  backend: PresenterBackend;
  badge: string;
  attempted: PresenterBackend[];
  fallbackReasons: string[];
}

export interface PresenterChainOptions extends PresenterOptions {
  /** Override automatic fallback order for testing or manual selection (default `'auto'`). */
  preference?: PresenterPreference;
  /** Injectable backend factories for deterministic unit tests. */
  factories?: {
    webgpu?: (
      canvas: HTMLCanvasElement,
      width: number,
      height: number,
      options: PresenterOptions,
    ) => Promise<FramePresenter | null>;
    webgl2?: (
      canvas: HTMLCanvasElement,
      width: number,
      height: number,
      options: PresenterOptions,
    ) => FramePresenter | null;
    cpu?: (
      canvas: HTMLCanvasElement,
      width: number,
      height: number,
    ) => FramePresenter | null;
  };
}

export class CpuCanvasPresenter implements FramePresenter {
  readonly backend = 'cpu' as const;
  readonly badge = BACKEND_BADGE_LABELS.cpu;

  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: CanvasRenderingContext2D;
  private disposed = false;

  private constructor(canvas: HTMLCanvasElement, ctx: CanvasRenderingContext2D) {
    this.canvas = canvas;
    this.ctx = ctx;
  }

  static create(canvas: HTMLCanvasElement, width: number, height: number): CpuCanvasPresenter | null {
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    if (width > 0 && height > 0) {
      canvas.width = width;
      canvas.height = height;
    }
    return new CpuCanvasPresenter(canvas, ctx);
  }

  presentRgba(rgba: Uint8Array, width: number, height: number): void {
    if (this.disposed) return;
    const expected = width * height * 4;
    if (width <= 0 || height <= 0 || rgba.byteLength !== expected) return;
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    const clamped = new Uint8ClampedArray(rgba.slice());
    const imageData = new ImageData(clamped, width, height);
    this.ctx.putImageData(imageData, 0, 0);
  }

  dispose(): void {
    this.disposed = true;
  }
}

/** No-op safety presenter used only if even a 2D canvas context cannot be created. */
class NullPresenter implements FramePresenter {
  readonly backend = 'cpu' as const;
  readonly badge = BACKEND_BADGE_LABELS.cpu;
  presentRgba(): void {}
  dispose(): void {}
}

export function resolveCandidateOrder(preference: PresenterPreference = 'auto'): PresenterBackend[] {
  switch (preference) {
    case 'webgpu':
      return ['webgpu', 'webgl2', 'cpu'];
    case 'webgl2':
      return ['webgl2', 'cpu'];
    case 'cpu':
      return ['cpu'];
    case 'auto':
    default:
      return ['webgpu', 'webgl2', 'cpu'];
  }
}

export async function createPresenterChain(
  canvas: HTMLCanvasElement,
  width: number,
  height: number,
  options: PresenterChainOptions = {},
): Promise<PresenterSelectionResult> {
  const candidates = resolveCandidateOrder(options.preference ?? 'auto');
  const attempted: PresenterBackend[] = [];
  const fallbackReasons: string[] = [];

  const webgpuFactory = options.factories?.webgpu ?? WebGpuPresenter.create;
  const webgl2Factory = options.factories?.webgl2 ?? WebGl2Presenter.create;
  const cpuFactory = options.factories?.cpu ?? CpuCanvasPresenter.create;

  for (const candidate of candidates) {
    attempted.push(candidate);
    try {
      let presenter: FramePresenter | null = null;
      if (candidate === 'webgpu') {
        presenter = await webgpuFactory(canvas, width, height, options);
      } else if (candidate === 'webgl2') {
        presenter = webgl2Factory(canvas, width, height, options);
      } else {
        presenter = cpuFactory(canvas, width, height);
      }
      if (presenter) {
        return {
          presenter,
          backend: presenter.backend,
          badge: presenter.badge,
          attempted,
          fallbackReasons,
        };
      }
      fallbackReasons.push(`${candidate}: unavailable`);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      fallbackReasons.push(`${candidate}: ${msg}`);
    }
  }

  const fallback = new NullPresenter();
  return {
    presenter: fallback,
    backend: 'cpu',
    badge: BACKEND_BADGE_LABELS.cpu,
    attempted,
    fallbackReasons,
  };
}
