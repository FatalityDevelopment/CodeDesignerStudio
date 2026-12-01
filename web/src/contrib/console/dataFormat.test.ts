import { describe, expect, it } from 'vitest';
import { applyFormats, directive, formatLength, stringSpan, type DataFormat } from './dataFormat';
import type { Instruction } from './cdp';

const line = (address: number): Instruction => ({
  address, bytes: 'AAAAAA==', mnemonic: 'nop', operands: '', text: 'nop', flow: 'INSTRUCTION_FLOW_NORMAL', in_delay_slot: false,
});

describe('data formats', () => {
  it('write elements as Code Designer does, little-endian', () => {
    const bytes = new Uint8Array([0x00, 0x00, 0xc0, 0x3f, 0x10, 0xa0, 0x12, 0x00, 0, 0, 0, 0, 0, 0, 0xf8, 0x3f]);
    expect(directive(bytes, 0, 'byte')).toEqual({ mnemonic: '.byte', operands: '$00' });
    expect(directive(bytes, 2, 'half')).toEqual({ mnemonic: '.half', operands: '$3FC0' });
    expect(directive(bytes, 4, 'word')).toEqual({ mnemonic: '.word', operands: '0x0012A010' });
    expect(directive(bytes, 0, 'float')).toEqual({ mnemonic: '.float', operands: '1.5' });
    expect(directive(bytes, 8, 'double')).toEqual({ mnemonic: '.double', operands: '1.5' });
    expect(directive(bytes, 0, 'dword').operands).toBe('0x0012A0103FC00000');
    expect(directive(new Uint8Array([0, 0, 0x80, 0x3f]), 0, 'float').operands).toBe('1.0');
    expect(formatLength('byte')).toBe(4);
    expect(formatLength('qword')).toBe(16);
  });

  it('measure zero-terminated strings, with the zeros padding them to a word', () => {
    const text = new TextEncoder().encode('SOCOM\0\0\0xyz');
    expect(stringSpan(text, 0)).toBe(8);
    // Padding that is not zero is left out; one character is not a string; nor is text with no zero.
    expect(stringSpan(new TextEncoder().encode('AB\0x'), 0)).toBe(3);
    expect(stringSpan(new TextEncoder().encode('A\0\0\0'), 0)).toBe(0);
    expect(stringSpan(new TextEncoder().encode('ABCD'), 0)).toBe(0);
  });

  it('show formatted stretches as data rows and the rest as instructions', () => {
    const memory = { start: 0x100, bytes: new Uint8Array(32) };
    memory.bytes.set([0x10, 0xa0, 0x12, 0x00], 4); // a pointer at 0x104
    memory.bytes.set(new TextEncoder().encode('HI\0\0'), 12); // a string at 0x10c
    const formats: DataFormat[] = [
      { space: 'ee', address: 0x104, length: 4, kind: 'word' },
      { space: 'ee', address: 0x10c, length: 4, kind: 'byte' },
      { space: 'ee', address: 0x110, length: 8, kind: 'dword' },
    ];
    const lines = [0x100, 0x104, 0x108, 0x10c, 0x110, 0x114, 0x118].map(line);
    const rows = applyFormats(lines, formats, 'ee', memory, v => (v === 0x12a010 ? '→ table' : ''));
    expect(rows.map(r => [r.address, r.text, r.hint ?? ''])).toEqual([
      [0x100, 'nop', ''],
      [0x104, '.word 0x0012A010', '→ table'],
      [0x108, 'nop', ''],
      [0x10c, '.byte $48', '→ "HI"'],
      [0x10d, '.byte $49', ''],
      [0x10e, '.byte $00', ''],
      [0x10f, '.byte $00', ''],
      [0x110, '.dword 0x0000000000000000', ''],
      [0x118, 'nop', ''],
    ]);
    expect(applyFormats(lines, formats, 'iop-ram', memory, () => '')).toHaveLength(7);
  });

  it('start a format the window opens inside at the element it opens in', () => {
    const memory = { start: 0x108, bytes: new Uint8Array(16) };
    const rows = applyFormats([0x108, 0x10c, 0x110].map(line), [{ space: 'ee', address: 0x100, length: 16, kind: 'dword' }], 'ee', memory, () => '');
    expect(rows.map(r => [r.address, r.mnemonic])).toEqual([[0x108, '.dword'], [0x110, 'nop']]);
  });
});
