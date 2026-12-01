// PS2 save icons: a save's icon.sys (its title, the background the browser draws behind the icon, the lights, and
// which model files to show) and the 3D models it names (.ico): animated meshes with a 128x128 texture.
// Ported from Code Designer's memory card browser (ps2-icon-parser.ts).
//
// A model is a header (magic 0x00010000, shape count, texture type, a reserved float, vertex count), then per vertex
// one position per animation shape, a normal (all signed 4.12 fixed point, four 16-bit words each), a texture
// coordinate (two 4.12 words) and an RGBA colour (0x80 is full). Then the animation: a header (magic 1, frame length,
// speed, play offset, frame count) and its frames (16 bytes, then 8 for each key past the first). The texture
// follows when bit 2 of the type is set: 128x128 16-bit ABGR1555, run-length compressed when bit 3 is set too.

export interface IconSys {
  title: string;
  /** How opaque the background is: 0 (clear) to 0x80 (opaque). */
  backgroundAlpha: number;
  /** The background's corners: top left, top right, bottom left, bottom right, RGB 0-255. */
  background: [Rgb, Rgb, Rgb, Rgb];
  lightDirections: [Vec3, Vec3, Vec3];
  lightColors: [Rgb, Rgb, Rgb];
  ambient: Rgb;
  /** The model files shown normally, while copying, and while deleting. */
  iconFiles: { normal: string; copy: string; delete: string };
}

export type Vec3 = [number, number, number];
export type Rgb = [number, number, number];

export interface IconModel {
  shapes: number;
  vertexCount: number;
  /** Per shape: x, y, z of every vertex. */
  positions: Float32Array[];
  normals: Float32Array;
  uvs: Float32Array;
  /** RGBA 0-1 per vertex. */
  colors: Float32Array;
  /** Frames one loop of the animation takes. */
  frameLength: number;
  speed: number;
  /** 128x128 RGBA, when the model has a texture. */
  texture?: Uint8Array;
}

export class IconError extends Error {}

export const ICON_SYS_SIZE = 964;
export const TEXTURE_SIZE = 128;
const TEXTURE_BYTES = TEXTURE_SIZE * TEXTURE_SIZE * 2;
const MODEL_MAGIC = 0x0001_0000;
const ANIMATION_MAGIC = 1;
const FIXED = 4096;

/** A string of printable ASCII from a zero-terminated field. */
function asciiz(b: Uint8Array, at: number, len: number): string {
  let s = '';
  for (let i = at; i < at + len && i < b.length && b[i] !== 0; i++) {
    if (b[i] >= 0x20 && b[i] < 0x7f) { s += String.fromCharCode(b[i]); }
  }
  return s.trim();
}

/** Reads a save's icon.sys; the title is decoded by `titleOf` (memcard.ts's iconSysTitle). */
export function parseIconSys(bytes: Uint8Array, titleOf: (iconSys: Uint8Array) => string | undefined): IconSys {
  if (bytes.length < ICON_SYS_SIZE) { throw new IconError(`icon.sys is too short (${bytes.length} bytes).`); }
  if (asciiz(bytes, 0, 4) !== 'PS2D') { throw new IconError('icon.sys does not start with PS2D.'); }
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const u32 = (at: number) => v.getUint32(at, true);
  const f32 = (at: number) => v.getFloat32(at, true);
  const rgbU = (at: number): Rgb => [u32(at) & 0xff, u32(at + 4) & 0xff, u32(at + 8) & 0xff];
  const rgbF = (at: number): Rgb => [f32(at), f32(at + 4), f32(at + 8)];
  return {
    title: titleOf(bytes) ?? '',
    backgroundAlpha: u32(12),
    background: [rgbU(16), rgbU(32), rgbU(48), rgbU(64)],
    lightDirections: [rgbF(80), rgbF(96), rgbF(112)],
    lightColors: [rgbF(128), rgbF(144), rgbF(160)],
    ambient: rgbF(176),
    iconFiles: { normal: asciiz(bytes, 260, 64), copy: asciiz(bytes, 324, 64), delete: asciiz(bytes, 388, 64) },
  };
}

/** Reads a .ico model. */
export function parseIcon(bytes: Uint8Array): IconModel {
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  const need = (n: number, what: string) => {
    if (at + n > bytes.length) { throw new IconError(`The icon ends in its ${what}.`); }
  };
  need(20, 'header');
  if (v.getUint32(0, true) !== MODEL_MAGIC) { throw new IconError('This is not a PS2 icon (bad magic).'); }
  const shapes = v.getUint32(4, true);
  const texType = v.getUint32(8, true);
  const vertexCount = v.getUint32(16, true);
  at = 20;
  if (shapes < 1 || shapes > 64) { throw new IconError(`The icon has ${shapes} animation shapes.`); }
  if (vertexCount < 1 || vertexCount > 65535 || vertexCount % 3) { throw new IconError(`The icon has ${vertexCount} vertices.`); }

  const positions = Array.from({ length: shapes }, () => new Float32Array(vertexCount * 3));
  const normals = new Float32Array(vertexCount * 3);
  const uvs = new Float32Array(vertexCount * 2);
  const colors = new Float32Array(vertexCount * 4);
  need(vertexCount * (shapes * 8 + 16), 'vertices');
  for (let i = 0; i < vertexCount; i++) {
    for (let s = 0; s < shapes; s++) {
      for (let k = 0; k < 3; k++) { positions[s][i * 3 + k] = v.getInt16(at + k * 2, true) / FIXED; }
      at += 8;
    }
    for (let k = 0; k < 3; k++) { normals[i * 3 + k] = v.getInt16(at + k * 2, true) / FIXED; }
    at += 8;
    uvs[i * 2] = v.getInt16(at, true) / FIXED;
    uvs[i * 2 + 1] = v.getInt16(at + 2, true) / FIXED;
    at += 4;
    for (let k = 0; k < 4; k++) { colors[i * 4 + k] = Math.min(1, bytes[at + k] / 0x80); }
    at += 4;
  }

  need(20, 'animation header');
  if (v.getUint32(at, true) !== ANIMATION_MAGIC) { throw new IconError('The icon\'s animation header is missing.'); }
  const frameLength = v.getUint32(at + 4, true);
  const speed = v.getFloat32(at + 8, true);
  const frames = v.getUint32(at + 16, true);
  at += 20;
  for (let f = 0; f < frames; f++) {
    need(16, 'animation frames');
    const keys = v.getUint32(at + 4, true);
    at += 16 + 8 * Math.max(0, keys - 1);
  }
  if (at > bytes.length) { throw new IconError('The icon ends in its animation frames.'); }

  let texture: Uint8Array | undefined;
  if (texType & 4) {
    const raw = texType & 8 ? decompress(bytes, at) : bytes.subarray(at, at + TEXTURE_BYTES);
    if (raw.length === TEXTURE_BYTES) { texture = abgr1555ToRgba(raw); }
  }
  return {
    shapes, vertexCount, positions, normals, uvs, colors, texture,
    frameLength: Math.max(1, frameLength),
    speed: Number.isFinite(speed) && speed > 0 ? speed : 1,
  };
}

/**
 * The texture's run-length coding: a 32-bit size, then 16-bit codes. Below 0x8000 a code repeats the next 16-bit
 * pixel that many times; from 0x8000 the next 0x10000 - code pixels are copied as they are.
 */
export function decompress(bytes: Uint8Array, at: number): Uint8Array {
  const out = new Uint8Array(TEXTURE_BYTES);
  if (at + 4 > bytes.length) { return out.subarray(0, 0); }
  const size = new DataView(bytes.buffer, bytes.byteOffset + at, 4).getUint32(0, true);
  const end = Math.min(bytes.length, at + 4 + size);
  let i = at + 4;
  let o = 0;
  while (i + 2 <= end && o < TEXTURE_BYTES) {
    const code = bytes[i] | (bytes[i + 1] << 8);
    i += 2;
    if (code & 0x8000) {
      const n = Math.min((0x10000 - code) * 2, TEXTURE_BYTES - o, end - i);
      out.set(bytes.subarray(i, i + n), o);
      o += n;
      i += (0x10000 - code) * 2;
    } else {
      if (i + 2 > end) { break; }
      for (let r = 0; r < code && o < TEXTURE_BYTES; r++) { out[o++] = bytes[i]; out[o++] = bytes[i + 1]; }
      i += 2;
    }
  }
  return out.subarray(0, o);
}

/** 16-bit ABGR1555 (red in the low bits) as opaque RGBA. */
export function abgr1555ToRgba(raw: Uint8Array): Uint8Array {
  const out = new Uint8Array((raw.length >> 1) * 4);
  const five = (x: number) => (x << 3) | (x >> 2);
  for (let p = 0; p < raw.length >> 1; p++) {
    const c = raw[p * 2] | (raw[p * 2 + 1] << 8);
    out[p * 4] = five(c & 0x1f);
    out[p * 4 + 1] = five((c >> 5) & 0x1f);
    out[p * 4 + 2] = five((c >> 10) & 0x1f);
    out[p * 4 + 3] = 255;
  }
  return out;
}

/** The shape to show at `seconds` into the animation, and how far it is towards the next one (0-1). */
export function animationAt(model: IconModel, seconds: number): { shape: number; next: number; t: number } {
  if (model.shapes < 2) { return { shape: 0, next: 0, t: 0 }; }
  const frame = (seconds * 60 * model.speed) % model.frameLength;
  const per = model.frameLength / model.shapes;
  const shape = Math.min(model.shapes - 1, Math.floor(frame / per));
  return { shape, next: (shape + 1) % model.shapes, t: (frame - shape * per) / per };
}

/** The centre and scale that fit every shape of the model in a unit sphere. */
export function fitOf(model: IconModel): { center: Vec3; scale: number } {
  const min = [Infinity, Infinity, Infinity];
  const max = [-Infinity, -Infinity, -Infinity];
  for (const p of model.positions) {
    for (let i = 0; i < p.length; i += 3) {
      for (let k = 0; k < 3; k++) { min[k] = Math.min(min[k], p[i + k]); max[k] = Math.max(max[k], p[i + k]); }
    }
  }
  const center: Vec3 = [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, (min[2] + max[2]) / 2];
  let r = 0;
  for (const p of model.positions) {
    for (let i = 0; i < p.length; i += 3) {
      r = Math.max(r, Math.hypot(p[i] - center[0], p[i + 1] - center[1], p[i + 2] - center[2]));
    }
  }
  return { center, scale: r > 0 ? 1 / r : 1 };
}
