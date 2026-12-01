// Draws PS2 save icons with WebGL 2, as the PS2 browser shows them: the model turning, its animation shapes blended,
// lit by its icon.sys's ambient and three directional lights, over the save's four-corner background.
//
// Browsers allow only a few WebGL contexts per page, and a card can hold dozens of saves, so one stage (one hidden
// context) draws every icon on the page in turn and copies each frame into that icon's own 2D canvas.

import { animationAt, fitOf, TEXTURE_SIZE, type IconModel, type IconSys } from './icon';

export interface IconView {
  model?: IconModel;
  sys?: IconSys;
  /** Draws the save's background behind the model. */
  background?: boolean;
}

interface Gpu {
  shapes: WebGLBuffer[];
  normals: WebGLBuffer;
  uvs: WebGLBuffer;
  colors: WebGLBuffer;
  texture: WebGLTexture | null;
  fit: ReturnType<typeof fitOf>;
}

const VERTEX = `#version 300 es
in vec3 position; in vec3 nextPosition; in vec3 normal; in vec2 uv; in vec4 color;
uniform float tween; uniform mat4 model; uniform mat4 projection;
out vec2 vUv; out vec4 vColor; out vec3 vNormal;
void main() {
  vUv = uv; vColor = color;
  vNormal = mat3(model) * normal;
  gl_Position = projection * model * vec4(mix(position, nextPosition, tween), 1.0);
}`;

const FRAGMENT = `#version 300 es
precision mediump float;
in vec2 vUv; in vec4 vColor; in vec3 vNormal;
uniform sampler2D tex; uniform bool hasTexture;
uniform vec3 ambient; uniform vec3 lightDir[3]; uniform vec3 lightColor[3];
out vec4 outColor;
void main() {
  vec3 n = normalize(gl_FrontFacing ? vNormal : -vNormal);
  vec3 light = ambient;
  for (int i = 0; i < 3; i++) { light += lightColor[i] * max(dot(n, -normalize(lightDir[i] + 1e-6)), 0.0); }
  vec3 base = hasTexture ? texture(tex, vUv).rgb * vColor.rgb : vColor.rgb;
  outColor = vec4(clamp(base * clamp(light, 0.0, 1.0), 0.0, 1.0), 1.0);
}`;

const BG_VERTEX = `#version 300 es
in vec2 corner; in vec3 color; out vec3 vColor;
void main() { vColor = color; gl_Position = vec4(corner, 0.0, 1.0); }`;

const BG_FRAGMENT = `#version 300 es
precision mediump float;
in vec3 vColor; uniform float alpha; out vec4 outColor;
void main() { outColor = vec4(vColor, alpha); }`;

/** 4x4 matrices, column-major. */
function perspective(fovY: number, aspect: number, near: number, far: number): Float32Array {
  const f = 1 / Math.tan(fovY / 2);
  const m = new Float32Array(16);
  m[0] = f / aspect; m[5] = f; m[10] = (far + near) / (near - far); m[11] = -1; m[14] = (2 * far * near) / (near - far);
  return m;
}

/** Turns about y by `yaw`, tilts about x by `pitch`, flips y (the PS2's points down), then moves back by `distance`. */
function modelMatrix(yaw: number, pitch: number, scale: number, center: [number, number, number], distance: number): Float32Array {
  const cy = Math.cos(yaw); const sy = Math.sin(yaw); const cp = Math.cos(pitch); const sp = Math.sin(pitch);
  // R = Rx(pitch) * Ry(yaw) * diag(1, -1, 1) * scale
  const r = [
    cy, sp * sy, -cp * sy,
    0, -cp, -sp,
    sy, -sp * cy, cp * cy,
  ];
  const m = new Float32Array(16);
  for (let c = 0; c < 3; c++) {
    for (let row = 0; row < 3; row++) { m[c * 4 + row] = r[c * 3 + row] * scale; }
  }
  // Translate so the model's centre is at the origin, then back by distance.
  for (let row = 0; row < 3; row++) {
    m[12 + row] = -(m[row] * center[0] + m[4 + row] * center[1] + m[8 + row] * center[2]);
  }
  m[14] -= distance;
  m[15] = 1;
  return m;
}

function compile(gl: WebGL2RenderingContext, vertex: string, fragment: string): WebGLProgram {
  const program = gl.createProgram()!;
  for (const [type, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]] as const) {
    const shader = gl.createShader(type)!;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) { throw new Error(gl.getShaderInfoLog(shader) ?? 'shader'); }
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) { throw new Error(gl.getProgramInfoLog(program) ?? 'program'); }
  return program;
}

export class IconStage {
  private readonly canvas = document.createElement('canvas');
  private readonly gl: WebGL2RenderingContext;
  private readonly program: WebGLProgram;
  private readonly bgProgram: WebGLProgram;
  private readonly bgBuffer: WebGLBuffer;
  private readonly gpu = new WeakMap<IconModel, Gpu>();
  private readonly views = new Map<HTMLCanvasElement, IconView>();
  private readonly start = performance.now();
  private frame = 0;

  constructor() {
    const gl = this.canvas.getContext('webgl2', { alpha: true, antialias: true, premultipliedAlpha: false });
    if (!gl) { throw new Error('WebGL 2 is not available.'); }
    this.gl = gl;
    this.program = compile(gl, VERTEX, FRAGMENT);
    this.bgProgram = compile(gl, BG_VERTEX, BG_FRAGMENT);
    this.bgBuffer = gl.createBuffer()!;
  }

  /** Draws `view` into `target` every frame until the returned function is called. */
  show(target: HTMLCanvasElement, view: IconView): () => void {
    this.views.set(target, view);
    if (!this.frame) { this.frame = requestAnimationFrame(this.tick); }
    return () => {
      this.views.delete(target);
      if (!this.views.size && this.frame) { cancelAnimationFrame(this.frame); this.frame = 0; }
    };
  }

  private tick = (): void => {
    this.frame = requestAnimationFrame(this.tick);
    if (document.hidden) { return; }
    const seconds = (performance.now() - this.start) / 1000;
    for (const [target, view] of this.views) {
      if (!target.isConnected || !target.clientWidth) { continue; }
      this.draw(target, view, seconds);
    }
  };

  private draw(target: HTMLCanvasElement, view: IconView, seconds: number): void {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = Math.round(target.clientWidth * dpr);
    const h = Math.round(target.clientHeight * dpr);
    if (target.width !== w || target.height !== h) { target.width = w; target.height = h; }
    const { gl, canvas } = this;
    if (canvas.width < w || canvas.height < h) {
      canvas.width = Math.max(canvas.width, w);
      canvas.height = Math.max(canvas.height, h);
    }
    gl.viewport(0, 0, w, h);
    gl.enable(gl.SCISSOR_TEST);
    gl.scissor(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (view.background && view.sys) { this.drawBackground(view.sys); }
    if (view.model) { this.drawModel(view.model, view.sys, w / h, seconds); }
    const ctx = target.getContext('2d');
    if (!ctx) { return; }
    ctx.clearRect(0, 0, w, h);
    ctx.drawImage(canvas, 0, canvas.height - h, w, h, 0, 0, w, h);
  }

  private drawBackground(sys: IconSys): void {
    const { gl } = this;
    const [tl, tr, bl, br] = sys.background.map(c => c.map(x => x / 255));
    const data = new Float32Array([
      -1, 1, ...tl, 1, 1, ...tr, -1, -1, ...bl, 1, -1, ...br,
    ]);
    gl.useProgram(this.bgProgram);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.bgBuffer);
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STREAM_DRAW);
    const corner = gl.getAttribLocation(this.bgProgram, 'corner');
    const color = gl.getAttribLocation(this.bgProgram, 'color');
    gl.enableVertexAttribArray(corner);
    gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 20, 0);
    gl.enableVertexAttribArray(color);
    gl.vertexAttribPointer(color, 3, gl.FLOAT, false, 20, 8);
    gl.uniform1f(gl.getUniformLocation(this.bgProgram, 'alpha'), Math.min(1, sys.backgroundAlpha / 0x80));
    gl.disable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.disable(gl.BLEND);
    gl.disableVertexAttribArray(corner);
    gl.disableVertexAttribArray(color);
  }

  private upload(model: IconModel): Gpu {
    const cached = this.gpu.get(model);
    if (cached) { return cached; }
    const { gl } = this;
    const buffer = (data: Float32Array) => {
      const b = gl.createBuffer()!;
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      return b;
    };
    let texture: WebGLTexture | null = null;
    if (model.texture) {
      texture = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, TEXTURE_SIZE, TEXTURE_SIZE, 0, gl.RGBA, gl.UNSIGNED_BYTE, model.texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    }
    const gpu: Gpu = {
      shapes: model.positions.map(buffer), normals: buffer(model.normals), uvs: buffer(model.uvs),
      colors: buffer(model.colors), texture, fit: fitOf(model),
    };
    this.gpu.set(model, gpu);
    return gpu;
  }

  private drawModel(model: IconModel, sys: IconSys | undefined, aspect: number, seconds: number): void {
    const { gl, program } = this;
    const gpu = this.upload(model);
    const { shape, next, t } = animationAt(model, seconds);
    gl.useProgram(program);
    const attrib = (name: string, buffer: WebGLBuffer, size: number) => {
      const at = gl.getAttribLocation(program, name);
      if (at < 0) { return; }
      gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
      gl.enableVertexAttribArray(at);
      gl.vertexAttribPointer(at, size, gl.FLOAT, false, 0, 0);
    };
    attrib('position', gpu.shapes[shape], 3);
    attrib('nextPosition', gpu.shapes[next], 3);
    attrib('normal', gpu.normals, 3);
    attrib('uv', gpu.uvs, 2);
    attrib('color', gpu.colors, 4);
    const u = (name: string) => gl.getUniformLocation(program, name);
    gl.uniform1f(u('tween'), t);
    gl.uniformMatrix4fv(u('projection'), false, perspective(Math.PI / 6, aspect, 0.1, 20));
    gl.uniformMatrix4fv(u('model'), false, modelMatrix(0.4 + seconds * 0.6, 0.12, gpu.fit.scale, gpu.fit.center, 4.2));
    gl.uniform1i(u('hasTexture'), gpu.texture ? 1 : 0);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, gpu.texture);
    gl.uniform1i(u('tex'), 0);
    const lit = sys && (sys.ambient.some(x => x > 0) || sys.lightColors.some(c => c.some(x => x > 0)));
    gl.uniform3fv(u('ambient'), lit ? sys.ambient : [1, 1, 1]);
    gl.uniform3fv(u('lightDir'), (sys?.lightDirections ?? [[0, 0, 1], [0, 0, 1], [0, 0, 1]]).flat());
    gl.uniform3fv(u('lightColor'), lit ? sys.lightColors.flat() : new Float32Array(9));
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LEQUAL);
    gl.drawArrays(gl.TRIANGLES, 0, model.vertexCount);
    gl.disable(gl.DEPTH_TEST);
  }
}
