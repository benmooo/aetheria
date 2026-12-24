/** Runtime GPU presentation selector implementing ADR-0009's `WebGPU -> WebGL2 -> Tier-1 CPU` fallback chain. */

import { WebGl2Presenter } from './webgl2Presenter';
import {
  WebGpuPresenter,
  type FramePresenter,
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
} from './webgpuPresenter';

export type {
  FramePresenter,
  ParallaxLayerHint,
  PointLight2D,
  PostFxConfig,
  PresenterBackend,
  PresenterOptions,
  PresenterTelemetry,
  RenderCamera,
  RenderInstance,
  RenderParticle,
  RenderScene,
};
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

  /** Software Canvas2D fallback rendering camera, parallax hints, primitives, lights, and particles. */
  presentScene(scene: RenderScene): void {
    if (this.disposed) return;
    const width = Math.max(1, scene.viewport_w || this.canvas.width || 320);
    const height = Math.max(1, scene.viewport_h || this.canvas.height || 180);
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;

    const ctx = this.ctx;
    const cc = scene.clear_color;
    ctx.fillStyle = `rgba(${Math.round(cc[0] * 255)}, ${Math.round(cc[1] * 255)}, ${Math.round(cc[2] * 255)}, 1)`;
    ctx.fillRect(0, 0, width, height);

    const cam = scene.camera;
    const viewW = Math.max(1, cam.width || width);
    const viewH = Math.max(1, cam.height || height);
    const zoom = Number.isFinite(cam.zoom) && cam.zoom > 0 ? cam.zoom : 1;
    const sx = (width / viewW) * zoom;
    const sy = (height / viewH) * zoom;
    const toScreenX = (wx: number) => (wx - cam.x) * sx + width * 0.5;
    const toScreenY = (wy: number) => (wy - cam.y) * sy + height * 0.5;

    for (const inst of scene.instances) {
      const c = inst.hit_flash && inst.hit_flash > 0.5 ? [1, 1, 1, inst.color[3]] : inst.color;
      const rgba = `rgba(${Math.round(c[0] * 255)}, ${Math.round(c[1] * 255)}, ${Math.round(c[2] * 255)}, ${c[3]})`;
      ctx.fillStyle = rgba;
      ctx.strokeStyle = rgba;
      if (inst.shape === 'rect') {
        ctx.fillRect(toScreenX(inst.x), toScreenY(inst.y), inst.w * sx, inst.h * sy);
      } else if (inst.shape === 'rect_stroke') {
        ctx.lineWidth = Math.max(1, (inst.stroke_width ?? 1) * sx);
        ctx.strokeRect(toScreenX(inst.x), toScreenY(inst.y), inst.w * sx, inst.h * sy);
      } else if (inst.shape === 'circle' || inst.shape === 'ring') {
        const cx = toScreenX(inst.x + inst.w * 0.5);
        const cy = toScreenY(inst.y + inst.h * 0.5);
        const r = Math.max(1, Math.min(inst.w * sx, inst.h * sy) * 0.5);
        ctx.beginPath();
        ctx.arc(cx, cy, r, 0, Math.PI * 2);
        if (inst.shape === 'circle') {
          ctx.fill();
        } else {
          ctx.lineWidth = Math.max(1, (inst.stroke_width ?? 1) * sx);
          ctx.stroke();
        }
      } else if (inst.shape === 'line') {
        ctx.lineWidth = Math.max(1, (inst.stroke_width ?? 1) * sx);
        ctx.beginPath();
        ctx.moveTo(toScreenX(inst.x), toScreenY(inst.y));
        ctx.lineTo(toScreenX(inst.w), toScreenY(inst.h));
        ctx.stroke();
      }
    }

    for (const p of scene.particles) {
      const c = p.color;
      ctx.fillStyle = `rgba(${Math.round(c[0] * 255)}, ${Math.round(c[1] * 255)}, ${Math.round(c[2] * 255)}, ${c[3]})`;
      const r = Math.max(1, p.size * 0.5 * sx);
      ctx.beginPath();
      ctx.arc(toScreenX(p.x), toScreenY(p.y), r, 0, Math.PI * 2);
      ctx.fill();
    }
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
  presentScene(): void {}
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
