import { packPostFxUniforms, packSceneBuffers } from './packScene';
import {
  destroySceneResources,
  ensureSceneCapacity,
  initSceneResources,
} from './pipelines';
import { WEBGPU_PRESENTER_WGSL } from './shaders';
import {
  GPU_BUFFER_USAGE_COPY_DST,
  GPU_BUFFER_USAGE_UNIFORM,
  GPU_TEXTURE_USAGE_COPY_DST,
  GPU_TEXTURE_USAGE_TEXTURE_BINDING,
  sanitizeColorGrading,
  type ColorGradingConfig,
  type FramePresenter,
  type GpuLikeBindGroup,
  type GpuLikeBuffer,
  type GpuLikeCanvasContext,
  type GpuLikeDevice,
  type GpuLikeNavigator,
  type GpuLikeRenderPipeline,
  type GpuLikeSampler,
  type GpuLikeTexture,
  type PresenterOptions,
  type PresenterTelemetry,
  type RenderScene,
  type ScenePipelineResources,
  type ScreenTransition,
} from './types';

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
  private colorGrading?: ColorGradingConfig;
  private transition?: ScreenTransition;
  private sceneRes: ScenePipelineResources | null;
  private disposed = false;
  private telemetry: PresenterTelemetry = {
    lastMode: 'none',
    lastPassCount: 0,
    lastAlphaInstances: 0,
    lastAdditiveInstances: 0,
    lastLightCount: 0,
    lastNormalLightCount: 0,
    lastTileCount: 0,
    lastBatchCount: 0,
    lastStateSwitchesSaved: 0,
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

    const sceneRes = initSceneResources(device, format, safeW, safeH);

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

  setExposure(exposure: number): void {
    if (this.disposed) return;
    this.exposure = Number.isFinite(exposure) && exposure > 0 ? exposure : 1.0;
    this.uniformData[0] = this.exposure;
    this.device.queue.writeBuffer(this.uniformBuffer, 0, this.uniformData);
  }

  setColorGrading(config?: ColorGradingConfig): void {
    if (this.disposed) return;
    this.colorGrading = config ? sanitizeColorGrading(config) : undefined;
  }

  setTransition(transition?: ScreenTransition): void {
    if (this.disposed) return;
    this.transition = transition;
  }

  getTelemetry(): PresenterTelemetry {
    return { ...this.telemetry };
  }

  /** Multi-pass Live WebGPU 2D scene renderer (instanced SDFs + lights + bloom + AgX tonemapping). */
  presentScene(scene: RenderScene): void {
    if (this.disposed) return;
    if (!this.sceneRes) {
      this.sceneRes = initSceneResources(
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

    const effectiveScene: RenderScene = {
      ...scene,
      color_grading: scene.color_grading ?? this.colorGrading,
      transition: scene.transition ?? this.transition,
    };
    const packed = packSceneBuffers(effectiveScene, width, height, this.exposure);
    const postFxData = packPostFxUniforms(
      effectiveScene,
      width,
      height,
      this.exposure,
      effectiveScene.color_grading,
      effectiveScene.transition,
    );
    ensureSceneCapacity(this.device, res, packed.alphaCount, packed.additiveCount, width, height);

    const halfW = Math.max(1, Math.floor(width / 2));
    const halfH = Math.max(1, Math.floor(height / 2));
    const bloomRadius = Math.max(0.5, scene.postfx.bloom_radius || 1.25);

    this.device.queue.writeBuffer(res.cameraBuffer, 0, packed.cameraUniforms);
    this.device.queue.writeBuffer(res.lightingBuffer, 0, packed.lightUniforms);
    this.device.queue.writeBuffer(res.postFxBuffer, 0, postFxData);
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
      lastNormalLightCount: packed.normalLightCount,
      lastTileCount: packed.tileInstanceCount,
      lastBatchCount: packed.sortReport.batch_count,
      lastStateSwitchesSaved: packed.sortReport.state_switches_saved,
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
      destroySceneResources(this.sceneRes);
      this.sceneRes = null;
    }
    this.context.unconfigure?.();
  }
}
