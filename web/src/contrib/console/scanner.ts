// The Cheat Scanner's model: value types and comparisons as CDP's Search names them, typed values turned into the
// bytes a search compares (and back), and a first scan's or next scan's request. Console-neutral: byte order comes
// from the memory space.

import { fromBase64, toBase64, type Value } from './cdp';

export type ScanType = 'u8' | 'u16' | 'u32' | 'u64' | 'i8' | 'i16' | 'i32' | 'i64' | 'f32' | 'f64' | 'bytes' | 'string';

export type ScanCompare =
  | 'equal' | 'not-equal' | 'greater' | 'less' | 'between' | 'unknown'
  | 'changed' | 'unchanged' | 'increased' | 'decreased' | 'increased-by' | 'decreased-by';

export const SCAN_TYPES: Array<{ id: ScanType; label: string }> = [
  { id: 'u8', label: 'Byte (u8)' }, { id: 'u16', label: '2 bytes (u16)' }, { id: 'u32', label: '4 bytes (u32)' },
  { id: 'u64', label: '8 bytes (u64)' }, { id: 'i8', label: 'Signed byte (i8)' }, { id: 'i16', label: 'Signed 2 bytes (i16)' },
  { id: 'i32', label: 'Signed 4 bytes (i32)' }, { id: 'i64', label: 'Signed 8 bytes (i64)' }, { id: 'f32', label: 'Float' },
  { id: 'f64', label: 'Double' }, { id: 'string', label: 'Text' }, { id: 'bytes', label: 'Byte pattern' },
];

export const COMPARES: Array<{ id: ScanCompare; label: string; first: boolean; next: boolean; values: 0 | 1 | 2 }> = [
  { id: 'equal', label: 'Exact value', first: true, next: true, values: 1 },
  { id: 'not-equal', label: 'Not equal to', first: true, next: true, values: 1 },
  { id: 'greater', label: 'Bigger than', first: true, next: true, values: 1 },
  { id: 'less', label: 'Smaller than', first: true, next: true, values: 1 },
  { id: 'between', label: 'Between', first: true, next: true, values: 2 },
  { id: 'unknown', label: 'Unknown initial value', first: true, next: false, values: 0 },
  { id: 'changed', label: 'Changed', first: false, next: true, values: 0 },
  { id: 'unchanged', label: 'Unchanged', first: false, next: true, values: 0 },
  { id: 'increased', label: 'Increased', first: false, next: true, values: 0 },
  { id: 'decreased', label: 'Decreased', first: false, next: true, values: 0 },
  { id: 'increased-by', label: 'Increased by', first: false, next: true, values: 1 },
  { id: 'decreased-by', label: 'Decreased by', first: false, next: true, values: 1 },
];

/** Text and byte patterns compare only these ways. */
export const PATTERN_COMPARES: ReadonlySet<ScanCompare> = new Set(['equal', 'not-equal', 'changed', 'unchanged']);

export const isPattern = (t: ScanType) => t === 'bytes' || t === 'string';
export const isFloat = (t: ScanType) => t === 'f32' || t === 'f64';

/** Bytes a value of the type takes (0: as long as the value). */
export function sizeOf(t: ScanType): number {
  return ({ u8: 1, i8: 1, u16: 2, i16: 2, u32: 4, i32: 4, f32: 4, u64: 8, i64: 8, f64: 8 } as Record<string, number>)[t] ?? 0;
}

export const wireType = (t: ScanType) => `SCAN_VALUE_TYPE_${t.toUpperCase()}`;
export const wireCompare = (c: ScanCompare) => `SCAN_COMPARISON_${c.toUpperCase().replace(/-/g, '_')}`;

export class ScanValueError extends Error {}

/**
 * A typed value as the bytes the search compares: integers in decimal, or hex with 0x (or when `hex` is set),
 * negative ones as two's complement; floats in decimal; text as Latin-1; byte patterns as hex pairs.
 */
export function encodeValue(text: string, t: ScanType, options: { hex?: boolean; bigEndian?: boolean } = {}): Uint8Array {
  const s = text.trim();
  if (t === 'string') {
    if (!text) { throw new ScanValueError('Type the text to look for.'); }
    return Uint8Array.from(text, c => c.charCodeAt(0) & 0xff);
  }
  if (t === 'bytes') {
    const hexText = s.replace(/^0x/i, '').replace(/[\s,]+/g, '');
    if (!hexText || hexText.length % 2 || /[^0-9a-f]/i.test(hexText)) { throw new ScanValueError('A byte pattern is pairs of hex digits: DE AD BE EF.'); }
    return Uint8Array.from(hexText.match(/../g)!, b => parseInt(b, 16));
  }
  const size = sizeOf(t);
  const out = new Uint8Array(size);
  const view = new DataView(out.buffer);
  const little = !options.bigEndian;
  if (isFloat(t)) {
    const n = Number(s);
    if (!s || !Number.isFinite(n)) { throw new ScanValueError(`${text} is not a number.`); }
    if (t === 'f32') { view.setFloat32(0, n, little); } else { view.setFloat64(0, n, little); }
    return out;
  }
  const negative = s.startsWith('-');
  const body = negative ? s.slice(1).trim() : s;
  const asHex = options.hex || /^0x/i.test(body);
  const digits = body.replace(/^0x/i, '');
  if (!digits || !(asHex ? /^[0-9a-f]+$/i : /^[0-9]+$/).test(digits)) { throw new ScanValueError(`${text} is not ${asHex ? 'a hex' : 'a whole'} number.`); }
  let n = BigInt(asHex ? `0x${digits}` : digits);
  if (negative) { n = -n; }
  const bits = BigInt(size * 8);
  const signed = t.startsWith('i');
  const min = signed || negative ? -(1n << (bits - 1n)) : 0n;
  const max = signed ? (1n << (bits - 1n)) - 1n : (1n << bits) - 1n;
  if (n < min || n > max) { throw new ScanValueError(`${text} does not fit in ${size} byte${size === 1 ? '' : 's'}.`); }
  const unsigned = BigInt.asUintN(size * 8, n);
  for (let i = 0; i < size; i++) {
    const byte = Number((unsigned >> BigInt(8 * i)) & 0xffn);
    out[little ? i : size - 1 - i] = byte;
  }
  return out;
}

/** A value's bytes shown as its type: decimal (or hex) integers, floats, text, or hex bytes. */
export function formatValue(bytes: Uint8Array, t: ScanType, options: { hex?: boolean; bigEndian?: boolean } = {}): string {
  if (t === 'string') { return String.fromCharCode(...bytes).replace(/[\x00-\x1f\x7f-\x9f]/g, '·'); }
  if (t === 'bytes') { return [...bytes].map(b => b.toString(16).toUpperCase().padStart(2, '0')).join(' '); }
  const size = sizeOf(t);
  if (bytes.length < size) { return ''; }
  const view = new DataView(bytes.buffer, bytes.byteOffset, size);
  const little = !options.bigEndian;
  if (t === 'f32') { return String(Math.fround(view.getFloat32(0, little))); }
  if (t === 'f64') { return String(view.getFloat64(0, little)); }
  let n = 0n;
  for (let i = 0; i < size; i++) { n |= BigInt(bytes[little ? i : size - 1 - i]) << BigInt(8 * i); }
  if (options.hex) { return `0x${n.toString(16).toUpperCase().padStart(size * 2, '0')}`; }
  return (t.startsWith('i') ? BigInt.asIntN(size * 8, n) : n).toString();
}

export function wireValue(bytes: Uint8Array): Value {
  return { bytes: toBase64(bytes) };
}

export function valueBytes(v: Value | null | undefined): Uint8Array | undefined {
  return v ? fromBase64(v.bytes) : undefined;
}

/** A search's request: its comparison and, when it takes them, its one or two values. */
export function searchValues(compare: ScanCompare, t: ScanType, a: string, b: string, options: { hex?: boolean; bigEndian?: boolean }) {
  const need = COMPARES.find(c => c.id === compare)?.values ?? 0;
  return {
    comparison: wireCompare(compare),
    ...(need >= 1 ? { value: wireValue(encodeValue(a, t, options)) } : {}),
    ...(need >= 2 ? { value_to: wireValue(encodeValue(b, t, options)) } : {}),
  };
}
