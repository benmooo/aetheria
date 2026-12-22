/** Zero-dependency WebGL2 GLSL 300 es quad presenter fallback for live RGBA frame upload. */

import type { FramePresenter, PresenterOptions } from './webgpuPresenter';

export const WEBGL2_VERTEX_SHADER = `#version 300 es
layout(location = 0) in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x * 0.5 + 0.5, 0.5 - a_pos.y * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}
`;

export const WEBGL2_FRAGMENT_SHADER = `#version 300 es
precision mediump float;
in vec2 v_uv;
uniform sampler2D u_frame;
uniform float u_exposure;
out vec4 outColor;
void main() {
  vec4 sampleColor = texture(u_frame, v_uv);
  vec3 scaled = clamp(sampleColor.rgb * u_exposure, 0.0, 1.0);
  outColor = vec4(scaled, sampleColor.a);
}
`;

function compileShader(
  gl: WebGL2RenderingContext,
  type: number,
  source: string,
): WebGLShader | null {
  const shader = gl.createShader(type);
  if (!shader) return null;
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    gl.deleteShader(shader);
    return null;
  }
  return shader;
}

export class WebGl2Presenter implements FramePresenter {
  readonly backend = 'webgl2' as const;
  readonly badge = 'WebGL2';

  private readonly canvas: HTMLCanvasElement;
  private readonly gl: WebGL2RenderingContext;
  private readonly program: WebGLProgram;
  private readonly vao: WebGLVertexArrayObject;
  private readonly vbo: WebGLBuffer;
  private readonly texture: WebGLTexture;
  private readonly exposureLoc: WebGLUniformLocation | null;
  private texWidth = 0;
  private texHeight = 0;
  private exposure: number;
  private disposed = false;

  private constructor(
    canvas: HTMLCanvasElement,
    gl: WebGL2RenderingContext,
    program: WebGLProgram,
    vao: WebGLVertexArrayObject,
    vbo: WebGLBuffer,
    texture: WebGLTexture,
    exposure: number,
  ) {
    this.canvas = canvas;
    this.gl = gl;
    this.program = program;
    this.vao = vao;
    this.vbo = vbo;
    this.texture = texture;
    this.exposure = exposure;
    this.exposureLoc = gl.getUniformLocation(program, 'u_exposure');
  }

  static create(
    canvas: HTMLCanvasElement,
    width: number,
    height: number,
    options: PresenterOptions = {},
  ): WebGl2Presenter | null {
    const gl = canvas.getContext('webgl2', {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: false,
    });
    if (!gl) return null;

    const vs = compileShader(gl, gl.VERTEX_SHADER, WEBGL2_VERTEX_SHADER);
    const fs = compileShader(gl, gl.FRAGMENT_SHADER, WEBGL2_FRAGMENT_SHADER);
    if (!vs || !fs) {
      if (vs) gl.deleteShader(vs);
      if (fs) gl.deleteShader(fs);
      return null;
    }

    const program = gl.createProgram();
    if (!program) {
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      return null;
    }
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      gl.deleteProgram(program);
      return null;
    }

    const vao = gl.createVertexArray();
    const vbo = gl.createBuffer();
    const texture = gl.createTexture();
    if (!vao || !vbo || !texture) {
      if (vao) gl.deleteVertexArray(vao);
      if (vbo) gl.deleteBuffer(vbo);
      if (texture) gl.deleteTexture(texture);
      gl.deleteProgram(program);
      return null;
    }

    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(
      gl.ARRAY_BUFFER,
      new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]),
      gl.STATIC_DRAW,
    );
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);

    const filter = options.pixelated === false ? gl.LINEAR : gl.NEAREST;
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);

    gl.useProgram(program);
    const frameLoc = gl.getUniformLocation(program, 'u_frame');
    if (frameLoc) gl.uniform1i(frameLoc, 0);

    if (width > 0 && height > 0) {
      canvas.width = width;
      canvas.height = height;
      gl.viewport(0, 0, width, height);
    }

    return new WebGl2Presenter(
      canvas,
      gl,
      program,
      vao,
      vbo,
      texture,
      options.exposure ?? 1.0,
    );
  }

  setExposure(exposure: number): void {
    this.exposure = Number.isFinite(exposure) && exposure > 0 ? exposure : 1.0;
  }

  presentRgba(rgba: Uint8Array, width: number, height: number): void {
    if (this.disposed) return;
    const expected = width * height * 4;
    if (width <= 0 || height <= 0 || rgba.byteLength !== expected) return;

    const gl = this.gl;
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    gl.viewport(0, 0, width, height);

    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    const upload = rgba.slice();
    if (width !== this.texWidth || height !== this.texHeight) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, upload);
      this.texWidth = width;
      this.texHeight = height;
    } else {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, upload);
    }

    gl.useProgram(this.program);
    if (this.exposureLoc) gl.uniform1f(this.exposureLoc, this.exposure);
    gl.bindVertexArray(this.vao);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.gl.deleteTexture(this.texture);
    this.gl.deleteBuffer(this.vbo);
    this.gl.deleteVertexArray(this.vao);
    this.gl.deleteProgram(this.program);
  }
}
