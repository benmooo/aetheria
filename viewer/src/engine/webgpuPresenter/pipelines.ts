import {
  WEBGPU_BLOOM_BLUR_WGSL,
  WEBGPU_BLOOM_EXTRACT_WGSL,
  WEBGPU_COMPOSITE_AGX_WGSL,
  WEBGPU_LIGHTING_WGSL,
  WEBGPU_SCENE_INSTANCED_WGSL,
} from './shaders';
import {
  GPU_BUFFER_USAGE_COPY_DST,
  GPU_BUFFER_USAGE_STORAGE,
  GPU_BUFFER_USAGE_UNIFORM,
  GPU_TEXTURE_USAGE_RENDER_ATTACHMENT,
  GPU_TEXTURE_USAGE_TEXTURE_BINDING,
  INITIAL_INSTANCE_CAPACITY,
  INSTANCE_BYTE_STRIDE,
  LIGHT_UNIFORM_FLOATS,
  POSTFX_UNIFORM_BYTES,
  type GpuLikeBindGroup,
  type GpuLikeDevice,
  type GpuLikeTexture,
  type ScenePipelineResources,
} from './types';

export function createRenderTarget(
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

export function rebuildSceneBindGroups(device: GpuLikeDevice, res: ScenePipelineResources): void {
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

export function initSceneResources(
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
      size: POSTFX_UNIFORM_BYTES,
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
    const hdrSceneTex = createRenderTarget(device, width, height);
    const litTex = createRenderTarget(device, width, height);
    const bloomATex = createRenderTarget(device, halfW, halfH);
    const bloomBTex = createRenderTarget(device, halfW, halfH);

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
    rebuildSceneBindGroups(device, res);
    return res;
  } catch {
    return null;
  }
}

export function ensureSceneCapacity(
  device: GpuLikeDevice,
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
    res.hdrSceneTex = createRenderTarget(device, width, height);
    res.litTex = createRenderTarget(device, width, height);
    res.bloomATex = createRenderTarget(device, halfW, halfH);
    res.bloomBTex = createRenderTarget(device, halfW, halfH);
    res.targetWidth = width;
    res.targetHeight = height;
    needRebuild = true;
  }
  if (alphaCount > res.alphaCapacity) {
    res.alphaInstanceBuffer.destroy();
    res.alphaCapacity = Math.max(alphaCount, res.alphaCapacity * 2);
    res.alphaInstanceBuffer = device.createBuffer({
      size: res.alphaCapacity * INSTANCE_BYTE_STRIDE,
      usage: GPU_BUFFER_USAGE_STORAGE | GPU_BUFFER_USAGE_COPY_DST,
    });
    needRebuild = true;
  }
  if (additiveCount > res.additiveCapacity) {
    res.additiveInstanceBuffer.destroy();
    res.additiveCapacity = Math.max(additiveCount, res.additiveCapacity * 2);
    res.additiveInstanceBuffer = device.createBuffer({
      size: res.additiveCapacity * INSTANCE_BYTE_STRIDE,
      usage: GPU_BUFFER_USAGE_STORAGE | GPU_BUFFER_USAGE_COPY_DST,
    });
    needRebuild = true;
  }
  if (needRebuild) {
    rebuildSceneBindGroups(device, res);
  }
}

export function destroySceneResources(res: ScenePipelineResources): void {
  res.cameraBuffer.destroy();
  res.lightingBuffer.destroy();
  res.postFxBuffer.destroy();
  res.blurHBuffer.destroy();
  res.blurVBuffer.destroy();
  res.alphaInstanceBuffer.destroy();
  res.additiveInstanceBuffer.destroy();
  res.hdrSceneTex.destroy();
  res.litTex.destroy();
  res.bloomATex.destroy();
  res.bloomBTex.destroy();
}
