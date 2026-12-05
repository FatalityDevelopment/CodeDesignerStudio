import { describe, expect, it } from 'vitest';
import { convertDs, detectDs, rawWrite } from './codes';

const lines = (...l: string[]) => l.join('\n');

describe('DS cheat conversion', () => {
  it('swaps the write sizes between Action Replay (0 = 32-bit) and CodeBreaker / raw (0 = 8-bit)', () => {
    const ar = lines('02123456 00000063', '12000010 0000FFFF', '22000020 000000FF');
    const cb = lines('22123456 00000063', '12000010 0000FFFF', '02000020 000000FF');
    expect(convertDs(ar, 'ar', 'cb')).toBe(cb);
    expect(convertDs(ar, 'ar', 'raw')).toBe(cb);
    expect(convertDs(cb, 'raw', 'ar')).toBe(ar);
  });

  it('keeps titles and notes between codes', () => {
    const ar = lines('Infinite Health', '02000100 00000063', '', 'Max Money', '02000200 0098967F');
    expect(convertDs(ar, 'ar', 'raw')).toBe(lines('Infinite Health', '22000100 00000063', '', 'Max Money', '22000200 0098967F'));
  });

  it('turns an Action Replay test block into a CodeBreaker D test guarding its lines, and back', () => {
    const ar = lines('92000100 00000040', '12000102 00000063', 'D2000000 00000000');
    expect(convertDs(ar, 'ar', 'cb')).toBe(lines('D2000100 01000040', '12000102 00000063'));
    expect(convertDs(lines('D2000100 01000040', '12000102 00000063'), 'cb', 'ar'))
      .toBe(lines('92000100 00000040', '12000102 00000063', 'D0000000 00000000'));
  });

  it('maps the test directions (Action Replay 3: value > memory, so memory < value)', () => {
    expect(convertDs(lines('72000100 00000010', '22000000 00000001', 'D0000000 00000000'), 'ar', 'cb'))
      .toBe(lines('D2000100 01200010', '02000000 00000001'));
    expect(convertDs(lines('82000100 00000010', '22000000 00000001', 'D0000000 00000000'), 'ar', 'cb'))
      .toBe(lines('D2000100 01300010', '02000000 00000001'));
  });

  it('reads an 8-bit CodeBreaker test as a masked 16-bit Action Replay test, and back', () => {
    const cb = lines('D2000101 01010005', '02000200 00000001');
    const ar = lines('92000100 00FF0500', '22000200 00000001', 'D0000000 00000000');
    expect(convertDs(cb, 'cb', 'ar')).toBe(ar);
    expect(convertDs(ar, 'ar', 'cb')).toBe(cb);
  });

  it('counts a two-line code as two lines of a D test', () => {
    const cb = lines('D2000100 02000001', '62000200 00000005', '00000010 20000000', '22000300 00000001');
    expect(convertDs(cb, 'cb', 'ar')).toBe(lines(
      '92000100 00000001', 'B2000200 00000000', '00000010 00000005', 'D3000000 00000000', 'D0000000 00000000',
      '02000300 00000001'));
  });

  it('converts pointer codes between Action Replay and CodeBreaker; raw refuses them', () => {
    const ar = lines('B2000200 00000000', '00000010 00000005', 'D2000000 00000000');
    expect(convertDs(ar, 'ar', 'cb')).toBe(lines('62000200 00000005', '00000010 20000000'));
    expect(() => convertDs(ar, 'ar', 'raw')).toThrow(/Line 2: raw codes cannot say a pointer write/);
  });

  it('converts increments (Action Replay load, add, store) to CodeBreaker 3 codes and back', () => {
    const ar = lines('D9000000 02000300', 'D4000000 00000001', 'D6000000 02000300', 'D2000000 00000000');
    expect(convertDs(ar, 'ar', 'cb')).toBe('3A000300 00000001');
    expect(convertDs('3A000300 00000001', 'cb', 'ar'))
      .toBe(lines('D9000000 02000300', 'D4000000 00000001', 'D6000000 02000300', 'D3000000 00000000'));
    expect(convertDs('32000300 00010002', 'cb', 'ar'))
      .toBe(lines('DA000000 02000300', 'D4000000 00000002', 'D7000000 02000300', 'D3000000 00000000'));
  });

  it('follows a constant offset (D3, DC) into plain writes', () => {
    const ar = lines('D3000000 02000000', '00000100 00000001', 'DC000000 00000010', '10000100 00000002', 'D2000000 00000000');
    expect(convertDs(ar, 'ar', 'raw')).toBe(lines('22000100 00000001', '12000110 00000002'));
  });

  it('expands Action Replay E patches into writes', () => {
    const ar = lines('E2000000 00000006', '44332211 00006655');
    expect(convertDs(ar, 'ar', 'raw')).toBe(lines('22000000 44332211', '02000004 00000055', '02000005 00000066'));
  });

  it('expands CodeBreaker sliders into writes', () => {
    expect(convertDs(lines('42000000 10030001', '00000005 00000002'), 'cb', 'raw'))
      .toBe(lines('12000000 00000005', '12000002 00000007', '12000004 00000009'));
  });

  it('drops the CodeBreaker game line and hooks, and refuses encrypted lists', () => {
    expect(convertDs(lines('8000ABCD 41424344', '22000000 00000001'), 'cb', 'ar')).toBe('02000000 00000001');
    expect(() => convertDs(lines('0000ABCD 41424344', '12345678 9ABCDEF0'), 'cb', 'ar')).toThrow(/Line 2: .*encrypted/);
  });

  it('refuses what the target cannot say, naming the line', () => {
    expect(() => convertDs('52000000 0000000A\n02000000 00000001\nD0000000 00000000', 'ar', 'cb')).toThrow(/Line 1: CodeBreaker DS cannot test 32 bits/);
    expect(() => convertDs('C0000000 00000004', 'ar', 'cb')).toThrow(/Line 1: C0 codes/);
    expect(() => convertDs('92000100 F0000040\n22000000 00000001', 'ar', 'cb')).toThrow(/cannot test with a mask/);
  });
});

describe('detectDs', () => {
  it('tells Action Replay by its terminators and CodeBreaker by its game line', () => {
    const ar = detectDs(lines('92000100 00000040', '12000102 00000063', 'D2000000 00000000'));
    expect(ar.ar).toBeGreaterThan(ar.cb);
    const cb = detectDs(lines('8000ABCD 41424344', '22000000 00000001'));
    expect(cb.cb).toBeGreaterThan(cb.ar);
    expect(detectDs('Just a title').raw).toBe(0);
    const small = detectDs('02000100 00000063');
    expect(small.ar).toBeGreaterThan(Math.max(small.cb, small.raw));
    const raw = detectDs('22000100 12345678');
    expect(raw.raw).toBeGreaterThan(raw.ar);
  });
});

describe('rawWrite', () => {
  it('writes bytes on the ARM9 bus with the widest aligned writes', () => {
    expect(rawWrite('arm9', 0x0200_0001, new Uint8Array([1, 2, 3, 4, 5, 6, 7])))
      .toEqual(['02000001 00000001', '12000002 00000302', '22000004 07060504']);
    expect(rawWrite('main-ram', 0x10, new Uint8Array([9]))).toEqual(['02000010 00000009']);
    expect(rawWrite('vram-a', 0, new Uint8Array([1]))).toBeUndefined();
  });
});
