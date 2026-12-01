import { describe, expect, it } from 'vitest';
import { encodeValue, formatValue, ScanValueError, searchValues, wireCompare, wireType } from './scanner';
import { fromBase64 } from './cdp';

const hex = (b: Uint8Array) => [...b].map(x => x.toString(16).padStart(2, '0')).join('');

describe('Cheat Scanner values', () => {
  it('encodes integers little-endian, hex with 0x or the Hex box, negatives as two\'s complement', () => {
    expect(hex(encodeValue('1000', 'u32'))).toBe('e8030000');
    expect(hex(encodeValue('0x3E8', 'u32'))).toBe('e8030000');
    expect(hex(encodeValue('3e8', 'u16', { hex: true }))).toBe('e803');
    expect(hex(encodeValue('-1', 'i16'))).toBe('ffff');
    expect(hex(encodeValue('-2', 'u8'))).toBe('fe');
    expect(hex(encodeValue('258', 'u16', { bigEndian: true }))).toBe('0102');
    expect(hex(encodeValue('18446744073709551615', 'u64'))).toBe('ffffffffffffffff');
  });

  it('refuses values that are not numbers or do not fit', () => {
    expect(() => encodeValue('256', 'u8')).toThrow(ScanValueError);
    expect(() => encodeValue('128', 'i8')).toThrow(/fit/);
    expect(() => encodeValue('12z', 'u32')).toThrow(/whole number/);
    expect(() => encodeValue('', 'f32')).toThrow(/not a number/);
    expect(() => encodeValue('ABC', 'bytes')).toThrow(/pairs/);
  });

  it('encodes floats, text and byte patterns', () => {
    expect(hex(encodeValue('1.5', 'f32'))).toBe('0000c03f');
    expect(hex(encodeValue('-0.25', 'f64'))).toBe('000000000000d0bf');
    expect(hex(encodeValue('SOCOM', 'string'))).toBe('534f434f4d');
    expect(hex(encodeValue('de ad, BE EF', 'bytes'))).toBe('deadbeef');
  });

  it('shows bytes as their type', () => {
    expect(formatValue(new Uint8Array([0xff, 0xff]), 'i16')).toBe('-1');
    expect(formatValue(new Uint8Array([0xff, 0xff]), 'u16')).toBe('65535');
    expect(formatValue(new Uint8Array([0xe8, 3, 0, 0]), 'u32', { hex: true })).toBe('0x000003E8');
    expect(formatValue(encodeValue('1.5', 'f32'), 'f32')).toBe('1.5');
    expect(formatValue(new Uint8Array([0x41, 0, 0x42]), 'string')).toBe('A·B');
    expect(formatValue(new Uint8Array([1]), 'u32')).toBe('');
  });

  it('builds a search request with only the values the comparison takes', () => {
    expect(wireType('i32')).toBe('SCAN_VALUE_TYPE_I32');
    expect(wireCompare('increased-by')).toBe('SCAN_COMPARISON_INCREASED_BY');
    expect(searchValues('changed', 'u32', 'x', 'y', {})).toEqual({ comparison: 'SCAN_COMPARISON_CHANGED' });
    const between = searchValues('between', 'u8', '1', '9', {});
    expect(Array.from(fromBase64(between.value!.bytes))).toEqual([1]);
    expect(Array.from(fromBase64(between.value_to!.bytes))).toEqual([9]);
  });
});
