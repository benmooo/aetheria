/** Zero-dependency WebGPU `<canvas>` WGSL quad presenter for live RGBA/HDR-ready frame upload. */

export type PresenterBackend = 'webgpu' | 'webgl2' | 'cpu';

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
  setExposure?(exposure: number): void;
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
  draw(vertexCount: number): void;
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
const GPU_BUFFER_USAGE_COPY_DST = 0x0008;
const GPU_TEXTURE_USAGE_COPY_DST = 0x0002;
const GPU_TEXTURE_USAGE_TEXTURE_BINDING = 0x0004;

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

export function isWebGpuAvailable(nav?: unknown): boolean {
  const target = (nav ?? (typeof navigator !== 'undefined' ? navigator : undefined)) as
    | GpuLikeNavigator
    | undefined;
  return Boolean(target?.gpu && typeof target.gpu.requestAdapter === 'function');
}

export class WebGpuPresenter implements FramePresenter {
  readonly backend = 'webgpu' as const;
  readonly badge = 'WebGPU';

  private readonly canvas: HTMLCanvasElement;
  private readonly context: GpuLikeCanvasContext;
  private readonly device: GpuLikeDevice;
  private readonly pipeline: GpuLikeRenderPipeline;
  private readonly sampler: GpuLikeSampler;
  private readonly uniformBuffer: GpuLikeBuffer;
  private readonly uniformData = new Float32Array(4);
  private texture: GpuLikeTexture;
  private bindGroup: GpuLikeBindGroup;
  private texWidth: number;
  private texHeight: number;
  private disposed = false;

  private constructor(
    canvas: HTMLCanvasElement,
    context: GpuLikeCanvasContext,
    device: GpuLikeDevice,
    pipeline: GpuLikeRenderPipeline,
    sampler: GpuLikeSampler,
    uniformBuffer: GpuLikeBuffer,
    width: number,
    height: number,
    exposure: number,
  ) {
    this.canvas = canvas;
    this.context = context;
    this.device = device;
    this.pipeline = pipeline;
    this.sampler = sampler;
    this.uniformBuffer = uniformBuffer;
    this.texWidth = Math.max(1, width);
    this.texHeight = Math.max(1, height);
    this.uniformData[0] = exposure;
    this.device.queue.writeBuffer(this.uniformBuffer, 0, this.uniformData);
    this.texture = this.allocateTexture(this.texWidth, this.texHeight);
    this.bindGroup = this.buildBindGroup(this.texture);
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

    const shaderModule = device.createShaderModule({ code: WEBGPU_PRESENTER_WGSL });
    const filter = options.pixelated === false ? 'linear' : 'nearest';
    const sampler = device.createSampler({
      magFilter: filter,
      minFilter: filter,
      addressModeU: 'clamp-to-edge',
      addressModeV: 'clamp-to-edge',
    });

    const uniformBuffer = device.createBuffer({
      size: 16,
      usage: GPU_BUFFER_USAGE_UNIFORM | GPU_BUFFER_USAGE_COPY_DST,
    });

    const pipeline = device.createRenderPipeline({
      layout: 'auto',
      vertex: { module: shaderModule, entryPoint: 'vs_main' },
      fragment: {
        module: shaderModule,
        entryPoint: 'fs_main',
        targets: [{ format }],
      },
      primitive: { topology: 'triangle-list' },
    });

    return new WebGpuPresenter(
      canvas,
      context,
      device,
      pipeline,
      sampler,
      uniformBuffer,
      width,
      height,
      options.exposure ?? 1.0,
    );
  }

  private allocateTexture(width: number, height: number): GpuLikeTexture {
    return this.device.createTexture({
      size: [width, height, 1],
      format: 'rgba8unorm',
      usage: GPU_TEXTURE_USAGE_COPY_DST | GPU_TEXTURE_USAGE_TEXTURE_BINDING,
    });
  }

  private buildBindGroup(texture: GpuLikeTexture): GpuLikeBindGroup {
    return this.device.createBindGroup({
      layout: this.pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: texture.createView() },
        { binding: 1, resource: this.sampler },
        { binding: 2, resource: { buffer: this.uniformBuffer } },
      ],
    });
  }

  setExposure(exposure: number): void {
    if (this.disposed) return;
    this.uniformData[0] = Number.isFinite(exposure) && exposure > 0 ? exposure : 1.0;
    this.device.queue.writeBuffer(this.uniformBuffer, 0, this.uniformData);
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
      this.texture = this.allocateTexture(width, height);
      this.bindGroup = this.buildBindGroup(this.texture);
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
    pass.setPipeline(this.pipeline);
    pass.setBindGroup(0, this.bindGroup);
    pass.draw(3);
    pass.end();
    this.device.queue.submit([encoder.finish()]);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.texture.destroy();
    this.uniformBuffer.destroy();
    this.context.unconfigure?.();
  }
}
