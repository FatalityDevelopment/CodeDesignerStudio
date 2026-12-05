import { describe, expect, it } from 'vitest';
import { findPattern, findRefs, labelEnd, lineText, parseBytePattern, searchRange, stringPattern, textMatcher } from './disasmSearch';
import type { TargetDescription } from './cdp';

/** Little-endian words as bytes. */
const words = (...ws: number[]) => new Uint8Array(new Uint32Array(ws).buffer);

describe('disassembly search', () => {
  it('parse byte patterns spaced, packed or with wildcards', () => {
    expect(parseBytePattern('0x12 34 AB cd')).toEqual([0x12, 0x34, 0xab, 0xcd]);
    expect(parseBytePattern('1234abcd')).toEqual([0x12, 0x34, 0xab, 0xcd]);
    expect(parseBytePattern('12 ?? cd')).toEqual([0x12, null, 0xcd]);
    expect(parseBytePattern('?? ??')).toBeNull();
    expect(parseBytePattern('12 zz')).toBeNull();
    expect(parseBytePattern('')).toBeNull();
  });

  it('find patterns at any offset, wildcards matching anything', () => {
    const data = new Uint8Array([1, 0x12, 9, 0xcd, 0x12, 0x12, 7, 0xcd]);
    expect(findPattern(data, [0x12, null, 0xcd])).toEqual([1, 5]);
    expect(findPattern(data, [null, 0x12])).toEqual([0, 3, 4]);
    expect(findPattern(data, [0x12], 2)).toEqual([1, 4]);
    expect(findPattern(data, stringPattern('\u0012\u0012')!)).toEqual([4]);
  });

  it('find calls, jumps, pointers and lui pairs that make an address', () => {
    const target = 0x0012_8010;
    const jal = (0x03 << 26) | (target >>> 2);
    const lui = (0x0f << 26) | (4 << 16) | 0x0013; // lui a0, 0x13 (0x8010 is negative as a low half)
    const addiu = (0x09 << 26) | (4 << 21) | (4 << 16) | 0x8010; // addiu a0, a0, -0x7ff0
    const luiOri = (0x0f << 26) | (5 << 16) | 0x0012; // lui a1, 0x12
    const ori = (0x0d << 26) | (5 << 21) | (5 << 16) | 0x8010; // ori a1, a1, 0x8010
    const lw = (0x23 << 26) | (6 << 21) | (2 << 16) | 0x8010; // lw v0, -0x7ff0(a2), with no lui for a2
    const data = words(0, jal, lui, 0, addiu, target, luiOri, ori, lw);
    expect(findRefs(data, 0x0010_0000, target)).toEqual([0x0010_0004, 0x0010_0008, 0x0010_0014, 0x0010_0018]);
  });

  it('a label names up to the next label, its size or 4 KiB', () => {
    const labels = [{ address: 0x100 }, { address: 0x140, size: 8 }, { address: 0x2000 }];
    expect(labelEnd(labels, 0)).toBe(0x140);
    expect(labelEnd(labels, 1)).toBe(0x148);
    expect(labelEnd(labels, 2)).toBe(0x3000);
  });

  it('match lines as text (any case) or regular expressions', () => {
    const line = lineText(0x100008, 'main', 'jal 0x0012a000', '→ sceCdRead');
    const text = textMatcher('text', 'SCECDREAD');
    expect(typeof text === 'function' && text(line)).toBe(true);
    const re = textMatcher('regex', '^00100008 main jal');
    expect(typeof re === 'function' && re(line)).toBe(true);
    expect(textMatcher('regex', '(')).toHaveProperty('error');
  });

  it('search the region holding the address, or the whole memory space', () => {
    const region = (name: string, start: number, length: number, mirror: boolean) =>
      ({ id: name, name, start, length, kind: '', description: '', view: '', children: [], io_registers: [], mirror_of: mirror ? { space: 'ee-ram', address: 0 } : null });
    const d = {
      spaces: [
        { id: 'ee', name: 'EE', kind: 'SPACE_KIND_CPU_BUS', size: 2 ** 32, base: 0, regions: [region('EE RAM', 0, 0x2000000, true), region('EE hardware', 0x10000000, 0x10000, false)] },
        { id: 'iop-ram', name: 'IOP RAM', kind: 'SPACE_KIND_MEMORY', size: 0x200000, base: 0, regions: [] },
      ],
    } as unknown as TargetDescription;
    expect(searchRange(d, 'ee', 0x123456)).toEqual({ start: 0, length: 0x2000000, name: 'EE RAM' });
    expect(searchRange(d, 'ee', 0x10000010)).toBeUndefined();
    expect(searchRange(d, 'iop-ram', 0x1000)).toEqual({ start: 0, length: 0x200000, name: 'IOP RAM' });
    // A bus that says what its regions are, not what they mirror (the DS's): RAM and ROM, not I/O.
    const ds = { spaces: [{ id: 'arm9', name: 'ARM9', kind: 'SPACE_KIND_CPU_BUS', size: 2 ** 32, base: 0, regions: [
      { ...region('Main RAM', 0x2000000, 0x1000000, false), kind: 'REGION_KIND_RAM' },
      { ...region('I/O registers', 0x4000000, 0x1000000, false), kind: 'REGION_KIND_IO' },
      { ...region('ARM9 BIOS', 0xFFFF0000, 0x10000, false), kind: 'REGION_KIND_ROM' },
    ] }] } as unknown as TargetDescription;
    expect(searchRange(ds, 'arm9', 0x2001234)).toEqual({ start: 0x2000000, length: 0x1000000, name: 'Main RAM' });
    expect(searchRange(ds, 'arm9', 0x4000208)).toBeUndefined();
    expect(searchRange(ds, 'arm9', 0xFFFF0000)).toEqual({ start: 0xFFFF0000, length: 0x10000, name: 'ARM9 BIOS' });
  });
});
