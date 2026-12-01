import { describe, expect, it } from 'vitest';
import { abgr1555ToRgba, animationAt, decompress, ICON_SYS_SIZE, IconError, parseIcon, parseIconSys } from './icon';
import { iconSysTitle } from './memcard';

/** Little-endian bytes from 16- and 32-bit words. */
class Writer {
  private readonly bytes: number[] = [];
  u8(...v: number[]) { this.bytes.push(...v.map(x => x & 0xff)); return this; }
  u16(...v: number[]) { for (const x of v) { this.u8(x, x >> 8); } return this; }
  u32(...v: number[]) { for (const x of v) { this.u8(x, x >> 8, x >> 16, x >> 24); } return this; }
  f32(v: number) { const b = new Uint8Array(new Float32Array([v]).buffer); return this.u8(...b); }
  done() { return new Uint8Array(this.bytes); }
}

/** A model of one triangle with two animation shapes; `texture` is appended after the animation as is. */
function model(texType: number, texture: Uint8Array = new Uint8Array(0)): Uint8Array {
  const w = new Writer().u32(0x0001_0000, 2, texType).f32(1).u32(3);
  for (let i = 0; i < 3; i++) {
    w.u16(i * 4096, 0, 0, 0); // shape 0: x = i
    w.u16(i * 4096, 4096, 0, 0); // shape 1: y = 1
    w.u16(0, 0, 4096, 0); // normal
    w.u16(2048, 1024); // uv 0.5, 0.25
    w.u8(0x80, 0x40, 0, 0x80); // colour
  }
  w.u32(1, 60).f32(2).u32(0, 2); // animation: 60 frames at speed 2, two frames
  w.u32(0, 3, 0, 0).u32(0, 0, 0, 0); // frame 0: three keys (two more after the first)
  w.u32(1, 1, 0, 0); // frame 1: one key
  return new Uint8Array([...w.done(), ...texture]);
}

describe('PS2 icons', () => {
  it('reads a model: shapes, normals, texture coordinates, colours and the animation', () => {
    const m = parseIcon(model(0));
    expect(m.shapes).toBe(2);
    expect(m.vertexCount).toBe(3);
    expect(Array.from(m.positions[0])).toEqual([0, 0, 0, 1, 0, 0, 2, 0, 0]);
    expect(Array.from(m.positions[1])).toEqual([0, 1, 0, 1, 1, 0, 2, 1, 0]);
    expect(Array.from(m.normals.subarray(0, 3))).toEqual([0, 0, 1]);
    expect(Array.from(m.uvs.subarray(0, 2))).toEqual([0.5, 0.25]);
    expect(Array.from(m.colors.subarray(0, 4))).toEqual([1, 0.5, 0, 1]);
    expect(m.frameLength).toBe(60);
    expect(m.speed).toBe(2);
    expect(m.texture).toBeUndefined();
  });

  it('reads an uncompressed texture after the animation frames', () => {
    const raw = new Uint8Array(128 * 128 * 2);
    raw[0] = 0x1f; // red
    raw[2] = 0x00; raw[3] = 0x7c; // blue
    const m = parseIcon(model(4, raw));
    expect(Array.from(m.texture!.subarray(0, 8))).toEqual([255, 0, 0, 255, 0, 0, 255, 255]);
  });

  it('reads a run-length compressed texture', () => {
    // Two literal pixels, then the rest repeated.
    const body = new Writer().u16(0x10000 - 2, 0x001f, 0x03e0).u16(128 * 128 - 2, 0x7c00).done();
    const tex = new Writer().u32(body.length).u8(...body).done();
    const m = parseIcon(model(4 | 8, tex));
    const t = m.texture!;
    expect(Array.from(t.subarray(0, 12))).toEqual([255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]);
    expect(Array.from(t.subarray(t.length - 4))).toEqual([0, 0, 255, 255]);
  });

  it('stops a compressed texture at its size', () => {
    const body = new Writer().u16(5, 0x1234).done();
    expect(decompress(new Writer().u32(body.length).u8(...body, 9, 9, 9, 9).done(), 0).length).toBe(10);
  });

  it('expands 5-bit channels to 8 bits', () => {
    expect(Array.from(abgr1555ToRgba(new Uint8Array([0xff, 0x7f])))).toEqual([255, 255, 255, 255]);
    expect(Array.from(abgr1555ToRgba(new Uint8Array([0x10, 0x00])))).toEqual([132, 0, 0, 255]);
  });

  it('refuses what is not a model', () => {
    expect(() => parseIcon(new Uint8Array(40))).toThrow(IconError);
    expect(() => parseIcon(model(0).subarray(0, 60))).toThrow(/ends in its vertices/);
  });

  it('steps through the shapes over the animation', () => {
    const m = parseIcon(model(0)); // 60 frames at speed 2: a loop every half second
    expect(animationAt(m, 0)).toEqual({ shape: 0, next: 1, t: 0 });
    expect(animationAt(m, 0.125)).toEqual({ shape: 0, next: 1, t: 0.5 });
    expect(animationAt(m, 0.375)).toEqual({ shape: 1, next: 0, t: 0.5 });
  });

  it('reads icon.sys: title, background, lights and model files', () => {
    const b = new Uint8Array(ICON_SYS_SIZE);
    b.set([0x50, 0x53, 0x32, 0x44]); // PS2D
    const v = new DataView(b.buffer);
    v.setUint16(6, 4, true); // second line starts at byte 4
    v.setUint32(12, 0x60, true);
    v.setUint32(16, 10, true); v.setUint32(20, 20, true); v.setUint32(24, 30, true);
    v.setFloat32(80, 0.5, true);
    v.setFloat32(176, 0.75, true);
    b.set([0x82, 0x60, 0x82, 0x61, 0x82, 0x62], 0xc0); // full-width "AB", then "C"
    b.set(new TextEncoder().encode('list.ico'), 260);
    b.set(new TextEncoder().encode('copy.ico'), 324);
    b.set(new TextEncoder().encode('del.ico'), 388);
    const sys = parseIconSys(b, iconSysTitle);
    expect(sys.title).toBe('AB C');
    expect(sys.backgroundAlpha).toBe(0x60);
    expect(sys.background[0]).toEqual([10, 20, 30]);
    expect(sys.lightDirections[0][0]).toBe(0.5);
    expect(sys.ambient[0]).toBe(0.75);
    expect(sys.iconFiles).toEqual({ normal: 'list.ico', copy: 'copy.ico', delete: 'del.ico' });
    expect(() => parseIconSys(new Uint8Array(ICON_SYS_SIZE), iconSysTitle)).toThrow(/PS2D/);
  });
});
