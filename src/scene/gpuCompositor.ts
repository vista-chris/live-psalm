/**
 * Color-managed WebGL2 scene compositor.
 *
 * Video-like layers (camera, capture, video device, media, browser/NDI) are
 * uploaded directly as GPU textures and transformed/blended on the GPU. Layers
 * whose drawing is inherently 2D (text, vectors, slides, nested scene graphs)
 * are rasterized into cached transparent canvases and then composited on the
 * GPU. This is the first production step toward the OBS-style GPU pipeline:
 * the final compositor, transform, rounded mask, opacity and alpha blending are
 * all in linear light, then encoded to sRGB once at presentation.
 *
 * Color pipeline:
 *   sRGB source texture -> sRGB-to-linear in shader -> RGBA16F linear render
 *   target (premultiplied alpha, ONE / ONE_MINUS_SRC_ALPHA) -> linear-to-sRGB
 *   presentation pass.
 *
 * HDR output is intentionally not enabled yet; the linear float target and
 * single presentation pass leave a clean place for HLG/PQ tone mapping later.
 */

import type { SceneDocument, SceneElement } from './types';
import type { SceneRenderContext } from './render';
import {
  drawSceneBackground,
  drawSceneElement,
  drawScenePresentationFallback
} from './render';
import { evaluateElementAnimation, resolveElementAnimation } from './animation';

export interface GpuPipelineCapabilities {
  backend: 'webgl2';
  colorSpace: 'srgb';
  workingColorSpace: 'linear-srgb';
  linearFloatTarget: boolean;
  hdr: false;
}

interface DirectSource {
  source: TexImageSource;
  width: number;
  height: number;
  crop: { left?: number; top?: number; right?: number; bottom?: number };
  fit: 'cover' | 'contain';
  radius: number;
  mirror: boolean;
  background: [number, number, number, number];
}

interface ComplexLayer {
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D;
  key: string;
  texture: WebGLTexture;
  version: number;
  uploadedVersion: number;
  width: number;
  height: number;
}

const objectIds = new WeakMap<object, number>();
let nextObjectId = 1;
function idOf(value: unknown): string {
  if (value === null || value === undefined) return '0';
  if (typeof value !== 'object') return String(value);
  let id = objectIds.get(value as object);
  if (!id) {
    id = nextObjectId++;
    objectIds.set(value as object, id);
  }
  return String(id);
}

function clampCropValue(value: number | undefined, max: number): number {
  return Math.min(max, Math.max(0, value ?? 0));
}

function directSourceFor(
  element: SceneElement,
  context: SceneRenderContext
): DirectSource | null {
  const elementCrop =
    'crop' in element && element.crop && typeof element.crop === 'object'
      ? (element.crop as { left?: number; top?: number; right?: number; bottom?: number })
      : {};
  const base = {
    crop: { ...elementCrop },
    radius: Math.max(0, 'radius' in element ? Number(element.radius) || 0 : 0),
    mirror: 'mirror' in element && element.mirror === true,
    background: [0, 0, 0, 0] as [number, number, number, number]
  };
  if (element.type === 'browser') {
    const image = context.browsers?.[element.id] || null;
    if (!image) return null;
    if ((element.blur ?? 0) > 0) return null;
    const width = 'naturalWidth' in image ? image.naturalWidth : image.width;
    const height = 'naturalHeight' in image ? image.naturalHeight : image.height;
    if (!width || !height) return null;
    return {
      ...base,
      source: image,
      width,
      height,
      fit: 'contain',
      // Browsers/NDI paint an opaque black frame behind contain content.
      background: [0, 0, 0, 1],
      crop: { ...(element.crop ?? {}) }
    };
  }
  let video: HTMLVideoElement | null | undefined = null;
  if (element.type === 'camera') {
    video = context.videos?.[element.deviceId || 'default'];
  } else if (
    element.type === 'videoDevice' ||
    element.type === 'display' ||
    element.type === 'window' ||
    element.type === 'media'
  ) {
    video = context.media?.[element.id];
  } else {
    return null;
  }
  if (!video || video.readyState < 2 || video.videoWidth === 0 || video.videoHeight === 0) return null;
  if ((element.blur ?? 0) > 0) return null;
  return {
    ...base,
    source: video,
    width: video.videoWidth,
    height: video.videoHeight,
    fit: element.fit ?? 'cover',
    radius: Math.max(0, Number(element.radius) || 0),
    mirror: 'mirror' in element && element.mirror === true,
    crop: { ...(element.crop ?? {}) }
  };
}

function compileShader(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader {
  const shader = gl.createShader(type);
  if (!shader) throw new Error('Could not create WebGL shader.');
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    const message = gl.getShaderInfoLog(shader) || 'WebGL shader compilation failed.';
    gl.deleteShader(shader);
    throw new Error(message);
  }
  return shader;
}

function linkProgram(
  gl: WebGL2RenderingContext,
  vertexSource: string,
  fragmentSource: string
): WebGLProgram {
  const program = gl.createProgram();
  if (!program) throw new Error('Could not create WebGL program.');
  const vertex = compileShader(gl, gl.VERTEX_SHADER, vertexSource);
  const fragment = compileShader(gl, gl.FRAGMENT_SHADER, fragmentSource);
  gl.attachShader(program, vertex);
  gl.attachShader(program, fragment);
  gl.linkProgram(program);
  gl.deleteShader(vertex);
  gl.deleteShader(fragment);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    const message = gl.getProgramInfoLog(program) || 'WebGL program link failed.';
    gl.deleteProgram(program);
    throw new Error(message);
  }
  return program;
}

const LAYER_VERTEX = `#version 300 es
precision highp float;
layout(location = 0) in vec2 a_position;
layout(location = 1) in vec2 a_local;
uniform vec2 u_canvas;
uniform vec2 u_frameSize;
out vec2 v_local;
void main() {
  v_local = a_local * u_frameSize;
  gl_Position = vec4(a_position.x / u_canvas.x * 2.0 - 1.0,
                     1.0 - a_position.y / u_canvas.y * 2.0, 0.0, 1.0);
}`;

const LAYER_FRAGMENT = `#version 300 es
precision highp float;
in vec2 v_local;
uniform sampler2D u_tex;
uniform vec2 u_frameSize;
uniform vec4 u_imageRect;
uniform vec4 u_crop;
uniform vec4 u_background;
uniform float u_radius;
uniform float u_opacity;
uniform float u_mirror;
out vec4 outColor;

vec3 srgbToLinear(vec3 c) {
  c = max(c, vec3(0.0));
  return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c));
}

float roundMask(vec2 p, vec2 halfSize, float radius) {
  if (radius < 0.0) return 1.0;
  float r = min(max(radius, 0.0), min(halfSize.x, halfSize.y));
  vec2 q = abs(p - halfSize) - (halfSize - vec2(r));
  float dist = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  float aa = max(fwidth(dist), 0.75);
  return 1.0 - smoothstep(-aa, aa, dist);
}

void main() {
  vec2 rect = u_imageRect.zw;
  vec2 n = (v_local - u_imageRect.xy) / max(rect, vec2(1.0));
  float inside = step(0.0, n.x) * step(n.x, 1.0) * step(0.0, n.y) * step(n.y, 1.0);
  vec2 c = clamp(n, 0.0, 1.0);
  if (u_mirror > 0.5) c.x = 1.0 - c.x;
  vec2 uv = vec2(u_crop.x + c.x * u_crop.z, 1.0 - (u_crop.y + c.y * u_crop.w));
  vec4 sampled = texture(u_tex, uv);
  vec3 linearRgb = srgbToLinear(sampled.rgb);
  vec4 imageColor = vec4(linearRgb * sampled.a, sampled.a);
  vec3 color = mix(u_background.rgb, imageColor.rgb, inside);
  float alpha = mix(u_background.a, imageColor.a, inside);
  float mask = roundMask(v_local, u_frameSize * 0.5, u_radius) * u_opacity;
  outColor = vec4(color * mask, alpha * mask);
}`;

const PRESENT_VERTEX = `#version 300 es
precision highp float;
layout(location = 0) in vec2 a_position;
out vec2 v_uv;
void main() {
  v_uv = a_position;
  gl_Position = vec4(a_position * 2.0 - 1.0, 0.0, 1.0);
}`;

const PRESENT_FRAGMENT = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
out vec4 outColor;
vec3 linearToSrgb(vec3 c) {
  c = clamp(c, 0.0, 1.0);
  return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}
void main() {
  vec4 linear = texture(u_tex, v_uv);
  outColor = vec4(linearToSrgb(linear.rgb), 1.0);
}`;

function tri(indices: number[]): Uint16Array {
  return new Uint16Array(indices);
}

export class GpuSceneCompositor {
  readonly available: boolean = true;
  readonly capabilities: GpuPipelineCapabilities;

  private readonly gl: WebGL2RenderingContext;
  private readonly canvas: HTMLCanvasElement;
  private width = 0;
  private height = 0;
  private targetFbo: WebGLFramebuffer | null = null;
  private targetTexture: WebGLTexture | null = null;
  private targetIsFloat = false;
  private readonly layerProgram: WebGLProgram;
  private readonly presentProgram: WebGLProgram;
  private readonly layerVao: WebGLVertexArrayObject | null;
  private readonly layerVbo: WebGLBuffer | null;
  private readonly presentVao: WebGLVertexArrayObject | null;
  private readonly presentVbo: WebGLBuffer | null;
  private readonly presentIndex: WebGLBuffer | null;
  private readonly complexLayers = new Map<string, ComplexLayer>();
  private readonly directTextures = new Map<string, { texture: WebGLTexture }>();
  private readonly presentIndexCount = 6;
  private disposed = false;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    const gl = canvas.getContext('webgl2', {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      premultipliedAlpha: false,
      preserveDrawingBuffer: false,
      powerPreference: 'high-performance'
    });
    if (!gl) throw new Error('WebGL2 is unavailable.');
    this.gl = gl;
    const floatTarget = Boolean(gl.getExtension('EXT_color_buffer_float'));
    this.targetIsFloat = floatTarget;
    this.capabilities = {
      backend: 'webgl2',
      colorSpace: 'srgb',
      workingColorSpace: 'linear-srgb',
      linearFloatTarget: floatTarget,
      hdr: false
    };
    this.layerProgram = linkProgram(gl, LAYER_VERTEX, LAYER_FRAGMENT);
    this.presentProgram = linkProgram(gl, PRESENT_VERTEX, PRESENT_FRAGMENT);
    // Layer geometry is dynamically uploaded (4 floats per vertex).
    const layerVao = gl.createVertexArray();
    const layerVbo = gl.createBuffer();
    if (!layerVao || !layerVbo) throw new Error('Could not create WebGL layer buffers.');
    gl.bindVertexArray(layerVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, layerVbo);
    gl.bufferData(gl.ARRAY_BUFFER, 8 * 4 * 4, gl.DYNAMIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 16, 0);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 16, 8);
    gl.bindVertexArray(null);
    this.layerVao = layerVao;
    this.layerVbo = layerVbo;
    // Present pass: full-screen triangle pair with normalized coordinates.
    const presentVao = gl.createVertexArray();
    const presentVbo = gl.createBuffer();
    const presentIndex = gl.createBuffer();
    if (!presentVao || !presentVbo || !presentIndex) throw new Error('Could not create WebGL present buffers.');
    gl.bindVertexArray(presentVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, presentVbo);
    gl.bufferData(
      gl.ARRAY_BUFFER,
      new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]),
      gl.STATIC_DRAW
    );
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, presentIndex);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, tri([0, 1, 2, 2, 1, 3]), gl.STATIC_DRAW);
    gl.bindVertexArray(null);
    this.presentVao = presentVao;
    this.presentVbo = presentVbo;
    this.presentIndex = presentIndex;
    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.CULL_FACE);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    this.resize(canvas.width, canvas.height);
  }

  resize(width: number, height: number) {
    if (this.disposed) return;
    const w = Math.max(1, Math.round(width));
    const h = Math.max(1, Math.round(height));
    if (this.width === w && this.height === h) return;
    this.width = w;
    this.height = h;
    this.canvas.width = w;
    this.canvas.height = h;
    const gl = this.gl;
    if (this.targetTexture) gl.deleteTexture(this.targetTexture);
    if (this.targetFbo) gl.deleteFramebuffer(this.targetFbo);
    this.targetTexture = gl.createTexture();
    this.targetFbo = gl.createFramebuffer();
    if (!this.targetTexture || !this.targetFbo) throw new Error('Could not create WebGL render target.');
    gl.bindTexture(gl.TEXTURE_2D, this.targetTexture);
    const tryFloat = this.targetIsFloat;
    gl.texImage2D(
      gl.TEXTURE_2D,
      0,
      tryFloat ? gl.RGBA16F : gl.RGBA8,
      w,
      h,
      0,
      gl.RGBA,
      tryFloat ? gl.HALF_FLOAT : gl.UNSIGNED_BYTE,
      null
    );
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.targetFbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.targetTexture, 0);
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE && tryFloat) {
      // A driver may expose the extension but reject RGBA16F attachments.
      this.targetIsFloat = false;
      this.capabilities.linearFloatTarget = false;
      gl.bindTexture(gl.TEXTURE_2D, this.targetTexture);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.targetTexture, 0);
    }
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
      throw new Error('WebGL linear render target is incomplete.');
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, w, h);
    // Layer canvases depend on output size; invalidate their cached textures.
    for (const layer of this.complexLayers.values()) {
      layer.width = 0;
      layer.height = 0;
      layer.key = '';
    }
  }

  private createTexture(): WebGLTexture {
    const gl = this.gl;
    const texture = gl.createTexture();
    if (!texture) throw new Error('Could not create WebGL texture.');
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return texture;
  }

  private uploadTexture(texture: WebGLTexture, source: TexImageSource, width: number, height: number) {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, source);
    void width;
    void height;
  }

  private ensureComplexLayer(
    id: string,
    key: string,
    draw: (ctx: CanvasRenderingContext2D) => void
  ): ComplexLayer {
    let layer = this.complexLayers.get(id);
    if (!layer) {
      const canvas = document.createElement('canvas');
      const ctx = canvas.getContext('2d');
      if (!ctx) throw new Error('Could not create a layer canvas.');
      const texture = this.createTexture();
      layer = {
        canvas,
        ctx,
        key: '',
        texture,
        version: 0,
        uploadedVersion: -1,
        width: 0,
        height: 0
      };
      this.complexLayers.set(id, layer);
    }
    if (layer.width !== this.width || layer.height !== this.height) {
      layer.canvas.width = this.width;
      layer.canvas.height = this.height;
      layer.width = this.width;
      layer.height = this.height;
      layer.key = '';
    }
    if (layer.key !== key) {
      layer.ctx.save();
      layer.ctx.setTransform(1, 0, 0, 1, 0, 0);
      layer.ctx.clearRect(0, 0, this.width, this.height);
      draw(layer.ctx);
      layer.ctx.restore();
      layer.key = key;
      layer.version += 1;
    }
    if (layer.uploadedVersion !== layer.version) {
      this.uploadTexture(layer.texture, layer.canvas, this.width, this.height);
      layer.uploadedVersion = layer.version;
    }
    return layer;
  }

  private setLayerUniforms(
    program: WebGLProgram,
    frameSize: [number, number],
    radius: number,
    opacity: number,
    imageRect: [number, number, number, number],
    crop: [number, number, number, number],
    mirror: boolean,
    background: [number, number, number, number]
  ) {
    const gl = this.gl;
    gl.uniform2f(gl.getUniformLocation(program, 'u_canvas'), this.width, this.height);
    gl.uniform2f(gl.getUniformLocation(program, 'u_frameSize'), frameSize[0], frameSize[1]);
    gl.uniform4f(gl.getUniformLocation(program, 'u_imageRect'), ...imageRect);
    gl.uniform4f(gl.getUniformLocation(program, 'u_crop'), ...crop);
    gl.uniform4f(gl.getUniformLocation(program, 'u_background'), ...background);
    gl.uniform1f(gl.getUniformLocation(program, 'u_radius'), radius);
    gl.uniform1f(gl.getUniformLocation(program, 'u_opacity'), opacity);
    gl.uniform1f(gl.getUniformLocation(program, 'u_mirror'), mirror ? 1 : 0);
  }

  private drawLayerQuad(
    texture: WebGLTexture,
    key: string,
    vertices: Float32Array,
    frameSize: [number, number],
    radius: number,
    opacity: number,
    imageRect: [number, number, number, number],
    crop: [number, number, number, number],
    mirror: boolean,
    background: [number, number, number, number]
  ) {
    const gl = this.gl;
    gl.useProgram(this.layerProgram);
    gl.bindVertexArray(this.layerVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.layerVbo);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, vertices);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.uniform1i(gl.getUniformLocation(this.layerProgram, 'u_tex'), 0);
    this.setLayerUniforms(
      this.layerProgram,
      frameSize,
      radius,
      opacity,
      imageRect,
      crop,
      mirror,
      background
    );
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    void key;
  }

  private drawComplexLayer(layer: ComplexLayer, id: string) {
    void id;
    const w = this.width;
    const h = this.height;
    const vertices = new Float32Array([
      0, 0, 0, 0,
      0, h, 0, 1,
      w, 0, 1, 0,
      w, h, 1, 1
    ]);
    this.drawLayerQuad(
      layer.texture,
      `complex:${id}`,
      vertices,
      [w, h],
      -1,
      1,
      [0, 0, w, h],
      [0, 0, 1, 1],
      false,
      [0, 0, 0, 0]
    );
  }

  private drawDirectElement(
    element: SceneElement,
    source: DirectSource,
    context: SceneRenderContext,
    scene: SceneDocument
  ) {
    const gl = this.gl;
    const timeMs = context.timeMs ?? performance.now();
    const motion = evaluateElementAnimation(
      resolveElementAnimation(element, scene.groups),
      timeMs
    );
    const opacity = (element.frame.opacity ?? 1) * motion.opacity;
    if (opacity <= 0) return;
    let textureEntry = this.directTextures.get(element.id);
    if (!textureEntry) {
      textureEntry = { texture: this.createTexture() };
      this.directTextures.set(element.id, textureEntry);
    }
    this.uploadTexture(textureEntry.texture, source.source, source.width, source.height);

    const frame = element.frame;
    const leftCrop = clampCropValue(source.crop.left, 0.9);
    const topCrop = clampCropValue(source.crop.top, 0.9);
    const rightCrop = clampCropValue(source.crop.right, 0.9 - leftCrop);
    const bottomCrop = clampCropValue(source.crop.bottom, 0.9 - topCrop);
    const srcW = Math.max(1, source.width * (1 - leftCrop - rightCrop));
    const srcH = Math.max(1, source.height * (1 - topCrop - bottomCrop));
    const scale =
      source.fit === 'cover'
        ? Math.max(frame.width / srcW, frame.height / srcH)
        : Math.min(frame.width / srcW, frame.height / srcH);
    const drawW = srcW * scale;
    const drawH = srcH * scale;

    const centerX = frame.x + frame.width / 2 + motion.translateX;
    const centerY = frame.y + frame.height / 2 + motion.translateY;
    const angle = ((frame.rotation ?? 0) + (motion.rotate || 0)) * (Math.PI / 180);
    const cos = Math.cos(angle);
    const sin = Math.sin(angle);
    const sc = motion.scale || 1;
    const scaleX = this.width / scene.canvas.width;
    const scaleY = this.height / scene.canvas.height;
    void scaleX;
    void scaleY;
    const points: Array<[number, number, number, number]> = [
      [frame.x, frame.y, 0, 0],
      [frame.x, frame.y + frame.height, 0, 1],
      [frame.x + frame.width, frame.y, 1, 0],
      [frame.x + frame.width, frame.y + frame.height, 1, 1]
    ];
    const vertices = new Float32Array(16);
    points.forEach(([px, py, lx, ly], index) => {
      const dx = (px - centerX) * sc;
      const dy = (py - centerY) * sc;
      const rx = dx * cos - dy * sin + centerX;
      const ry = dx * sin + dy * cos + centerY;
      vertices[index * 4] = rx;
      vertices[index * 4 + 1] = ry;
      vertices[index * 4 + 2] = lx;
      vertices[index * 4 + 3] = ly;
    });
    this.drawLayerQuad(
      textureEntry.texture,
      `direct:${element.id}`,
      vertices,
      [frame.width, frame.height],
      source.radius,
      opacity,
      [(frame.width - drawW) / 2, (frame.height - drawH) / 2, drawW, drawH],
      [leftCrop, topCrop, 1 - leftCrop - rightCrop, 1 - topCrop - bottomCrop],
      source.mirror,
      source.background
    );
    void gl;
  }

  render(
    scene: SceneDocument,
    context: SceneRenderContext,
    width: number,
    height: number
  ): boolean {
    if (this.disposed || !this.available) return false;
    this.resize(width, height);
    const gl = this.gl;
    const w = this.width;
    const h = this.height;
    if (!this.targetFbo || !this.targetTexture) return false;
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.targetFbo);
    gl.viewport(0, 0, w, h);
    gl.disable(gl.BLEND);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendEquation(gl.FUNC_ADD);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

    const usedComplex = new Set<string>();
    const usedDirect = new Set<string>();
    const timeMs = context.timeMs ?? performance.now();
    const renderContext = { ...context, timeMs };

    const backgroundLayer = this.ensureComplexLayer(
      '__background',
      `${scene.id}:${scene.updatedAt}:${idOf(scene.canvas.background)}:${idOf(context.assets)}:${Math.floor(timeMs / 1000)}`,
      ctx => drawSceneBackground(ctx, scene, w, h)
    );
    usedComplex.add('__background');
    this.drawComplexLayer(backgroundLayer, '__background');

    const presentation = context.slide?.presentation;
    const hasPresentationElement = scene.elements.some(element => element.type === 'presentation');
    const paintPresentationFallback = Boolean(presentation && !hasPresentationElement);
    if (paintPresentationFallback) {
      const fallbackLayer = this.ensureComplexLayer(
        '__presentation_fallback',
        `${JSON.stringify(context.slide ?? null)}:${JSON.stringify(context.theme ?? null)}:${idOf(context.assets)}:${scene.updatedAt}:${Math.floor(timeMs / 1000)}`,
        ctx => drawScenePresentationFallback(ctx, scene, renderContext, w, h)
      );
      usedComplex.add('__presentation_fallback');
      this.drawComplexLayer(fallbackLayer, '__presentation_fallback');
    }

    const ordered = [...scene.elements]
      .filter(element => element.visible)
      .sort((a, b) => a.zIndex - b.zIndex);
    for (const element of ordered) {
      if (
        paintPresentationFallback &&
        element.type === 'text' &&
        element.binding &&
        element.binding.startsWith('slide.')
      ) {
        continue;
      }
      const direct = directSourceFor(element, renderContext);
      if (direct) {
        usedDirect.add(element.id);
        this.drawDirectElement(element, direct, renderContext, scene);
        continue;
      }
      const animation = resolveElementAnimation(element, scene.groups);
      const animated = Boolean(animation && animation.preset !== 'none');
      const layerId = `el:${element.id}`;
      const key = [
        scene.updatedAt,
        JSON.stringify(element),
        JSON.stringify(context.theme ?? null),
        JSON.stringify(context.slide ?? null),
        idOf(context.assets),
        idOf(context.scenes),
        animated
          ? Math.round(timeMs)
          : element.type === 'image' || element.type === 'presentation' || element.type === 'scene'
            ? Math.floor(timeMs / 1000)
            : 'static'
      ].join('|');
      const layer = this.ensureComplexLayer(layerId, key, ctx =>
        drawSceneElement(ctx, scene, element, renderContext, w, h)
      );
      usedComplex.add(layerId);
      this.drawComplexLayer(layer, layerId);
    }

    for (const [id, layer] of [...this.complexLayers]) {
      if (usedComplex.has(id)) continue;
      gl.deleteTexture(layer.texture);
      this.complexLayers.delete(id);
    }
    for (const [id, entry] of [...this.directTextures]) {
      if (usedDirect.has(id)) continue;
      gl.deleteTexture(entry.texture);
      this.directTextures.delete(id);
    }

    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, w, h);
    gl.disable(gl.BLEND);
    gl.useProgram(this.presentProgram);
    gl.bindVertexArray(this.presentVao);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.targetTexture);
    gl.uniform1i(gl.getUniformLocation(this.presentProgram, 'u_tex'), 0);
    gl.drawElements(gl.TRIANGLES, this.presentIndexCount, gl.UNSIGNED_SHORT, 0);
    gl.bindVertexArray(null);
    return true;
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    const gl = this.gl;
    for (const layer of this.complexLayers.values()) gl.deleteTexture(layer.texture);
    this.complexLayers.clear();
    for (const entry of this.directTextures.values()) gl.deleteTexture(entry.texture);
    this.directTextures.clear();
    if (this.targetTexture) gl.deleteTexture(this.targetTexture);
    if (this.targetFbo) gl.deleteFramebuffer(this.targetFbo);
    gl.deleteProgram(this.layerProgram);
    gl.deleteProgram(this.presentProgram);
    if (this.layerVbo) gl.deleteBuffer(this.layerVbo);
    if (this.layerVao) gl.deleteVertexArray(this.layerVao);
    if (this.presentVbo) gl.deleteBuffer(this.presentVbo);
    if (this.presentIndex) gl.deleteBuffer(this.presentIndex);
    if (this.presentVao) gl.deleteVertexArray(this.presentVao);
    gl.getExtension('WEBGL_lose_context')?.loseContext();
  }
}

/** Probe using a throwaway context so a failed initialisation never steals the visible canvas. */
export function isGpuCompositorSupported(): boolean {
  if (typeof document === 'undefined') return false;
  try {
    if (localStorage.getItem('live_psalms_disable_webgl_compositor') === '1') return false;
  } catch {}
  const probe = document.createElement('canvas');
  probe.width = 16;
  probe.height = 16;
  try {
    const compositor = new GpuSceneCompositor(probe);
    const ok = compositor.available;
    compositor.dispose();
    return ok;
  } catch {
    return false;
  }
}
