import { describe, expect, it } from 'vitest';
import { detectRaw, rawWrite, XBOX_CHEAT_FORMATS } from './formats';

describe('Xbox raw codes', () => {
  it('write bytes at linear addresses with the widest aligned writes', () => {
    expect(rawWrite('x86', 0x0012_3456, new Uint8Array([1, 2, 3, 4, 5]))).toEqual([
      '10123456 00000201',
      '10123458 00000403',
      '0012345A 00000005',
    ]);
    expect(rawWrite('x86', 0x0010_0000, new Uint8Array([0x78, 0x56, 0x34, 0x12]))).toEqual(['20100000 12345678']);
  });

  it('write only in the CPU\'s space, below 28 bits', () => {
    expect(rawWrite('ram', 0x100, new Uint8Array([1]))).toBeUndefined();
    expect(rawWrite('x86', 0x8001_0000, new Uint8Array([1]))).toBeUndefined();
  });

  it('are detected by their code types', () => {
    expect(detectRaw('Infinite ammo\n2012ABC0 00000063\nD0100000 00000001')).toBe(1);
    expect(detectRaw('C0010000 00000003\n2012ABC0 00000063')).toBe(1);
    expect(detectRaw('F0000000 00000000')).toBe(0);
    expect(detectRaw('no codes here')).toBe(0);
  });

  it('are the pack\'s raw format, for the engine\'s xbox-raw', () => {
    expect(XBOX_CHEAT_FORMATS.map(f => [f.id, f.console, f.raw])).toEqual([['xbox.raw', 'xbox', true]]);
  });
});
