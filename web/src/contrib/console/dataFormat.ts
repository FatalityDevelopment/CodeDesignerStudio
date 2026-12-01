// Data formats in the Disassembly editor, as Code Designer's: a stretch of memory shown as .byte/.half/.word/.dword/
// .qword/.float/.double rows instead of instructions, one row an element. A .byte format placed at the start of a
// zero-terminated string covers the whole string (and the zeros padding it to a word), with the text as its comment.
// Little-endian, as the PS2 is; the listing's other CPUs get the same until a big-endian console needs otherwise.

import { hex, toBase64, type Instruction } from './cdp';

export type DataKind = 'byte' | 'half' | 'word' | 'dword' | 'qword' | 'float' | 'double';

/** The formats with Code Designer's keys, in its menu order. */
export const DATA_KINDS: ReadonlyArray<{ kind: DataKind; key: string; label: string }> = [
  { kind: 'byte', key: 'B', label: '.byte' },
  { kind: 'half', key: 'H', label: '.half' },
  { kind: 'word', key: 'W', label: '.word' },
  { kind: 'float', key: 'F', label: '.float' },
  { kind: 'dword', key: 'D', label: '.dword' },
  { kind: 'double', key: '', label: '.double' },
  { kind: 'qword', key: 'Q', label: '.qword' },
];

/** A stretch of memory shown as data. */
export interface DataFormat { space: string; address: number; length: number; kind: DataKind }

/** Bytes in one element. */
export function unitOf(kind: DataKind): number {
  return { byte: 1, half: 2, word: 4, float: 4, dword: 8, double: 8, qword: 16 }[kind];
}

/** How much a format set on a row covers: a word, or one element when that is longer (Code Designer's lengths). */
export function formatLength(kind: DataKind): number {
  return Math.max(4, unitOf(kind));
}

const le = (bytes: Uint8Array, at: number, n: number) => {
  let v = 0n;
  for (let k = n - 1; k >= 0; k--) { v = (v << 8n) | BigInt(bytes[at + k]); }
  return v;
};

/** "1.5", "1.0" (a float that looks like an integer keeps its point), "NaN", "-Infinity". */
function floatText(value: number, digits: number): string {
  if (Number.isNaN(value)) { return 'NaN'; }
  if (!Number.isFinite(value)) { return value > 0 ? 'Infinity' : '-Infinity'; }
  const text = Number(value.toPrecision(digits)).toString();
  return /[.eE]/.test(text) ? text : `${text}.0`;
}

/** An element as Code Designer writes it: ".word 0x0012A000", ".byte $41", ".float 1.5". */
export function directive(bytes: Uint8Array, at: number, kind: DataKind): { mnemonic: string; operands: string } {
  const view = new DataView(bytes.buffer, bytes.byteOffset + at, unitOf(kind));
  const hexOf = (n: number) => le(bytes, at, n).toString(16).toUpperCase().padStart(2 * n, '0');
  switch (kind) {
    case 'byte': return { mnemonic: '.byte', operands: `$${hexOf(1)}` };
    case 'half': return { mnemonic: '.half', operands: `$${hexOf(2)}` };
    case 'word': return { mnemonic: '.word', operands: `0x${hexOf(4)}` };
    case 'dword': return { mnemonic: '.dword', operands: `0x${hexOf(8)}` };
    case 'qword': return { mnemonic: '.qword', operands: `0x${hexOf(16)}` };
    case 'float': return { mnemonic: '.float', operands: floatText(view.getFloat32(0, true), 9) };
    case 'double': return { mnemonic: '.double', operands: floatText(view.getFloat64(0, true), 17) };
  }
}

/** Bytes a printable ASCII string at `at` takes with its zero (padded with zeros to a word when they are there);
 *  0 when there is no such string (fewer than two characters, or no zero within `bytes`). */
export function stringSpan(bytes: Uint8Array, at: number): number {
  let end = at;
  while (end < bytes.length && bytes[end] >= 0x20 && bytes[end] < 0x7f) { end++; }
  if (end - at < 2 || end >= bytes.length || bytes[end] !== 0) { return 0; }
  const length = end + 1 - at;
  const padded = (length + 3) & ~3;
  for (let k = at + length; k < at + padded; k++) { if (k >= bytes.length || bytes[k] !== 0) { return length; } }
  return padded;
}

/** The format covering an address, if any. */
export function formatAt(formats: ReadonlyArray<DataFormat>, space: string, address: number): DataFormat | undefined {
  return formats.find(f => f.space === space && address >= f.address && address < f.address + f.length);
}

/**
 * The rows to show for loaded `lines`: instructions, except where a format covers them, where each element of the
 * format is a row. `memory` holds the bytes from `memory.start` (at least the lines' span; more lets a string run on).
 * `pointer` names a word that looks like an address ("→ sceCdRead"), or says nothing.
 */
export function applyFormats(
  lines: ReadonlyArray<Instruction>, formats: ReadonlyArray<DataFormat>, space: string,
  memory: { start: number; bytes: Uint8Array } | null, pointer: (value: number) => string,
): Instruction[] {
  if (!memory || !formats.some(f => f.space === space)) { return [...lines]; }
  const out: Instruction[] = [];
  let skipUntil = -Infinity;
  for (const line of lines) {
    if (line.address < skipUntil) { continue; }
    const f = formatAt(formats, space, line.address);
    if (!f) { out.push(line); continue; }
    const unit = unitOf(f.kind);
    let end = f.address + f.length;
    let comment = '';
    const offset = f.address - memory.start;
    if (f.kind === 'byte' && offset >= 0 && offset < memory.bytes.length) {
      const span = stringSpan(memory.bytes, offset);
      if (span) {
        end = Math.max(end, f.address + span);
        comment = `→ "${new TextDecoder().decode(memory.bytes.subarray(offset, offset + span).filter(b => b !== 0))}"`;
      }
    }
    // Rows from the element the window starts in, to the end of the format, padded to whole instructions.
    const first = f.address + Math.floor((line.address - f.address) / unit) * unit;
    const stop = f.kind === 'byte' ? (end + 3) & ~3 : end;
    for (let at = first; at + unit <= stop; at += unit) {
      const i = at - memory.start;
      if (i < 0 || i + unit > memory.bytes.length) { break; }
      const element = memory.bytes.slice(i, i + unit);
      const { mnemonic, operands } = directive(memory.bytes, i, at < end ? f.kind : 'byte');
      const value = unit === 4 && f.kind === 'word' ? Number(le(memory.bytes, i, 4)) : null;
      out.push({
        address: at, bytes: toBase64(element), mnemonic, operands, text: `${mnemonic} ${operands}`,
        target: null, flow: 'INSTRUCTION_FLOW_NORMAL', in_delay_slot: false,
        hint: at === f.address ? comment || (value !== null ? pointer(value) : '') : value !== null ? pointer(value) : '',
        data: f.kind,
      });
    }
    skipUntil = stop;
  }
  return out;
}

/** "0x0012A000" for a word value, as pointer comments write it. */
export function pointerText(value: number): string {
  return `0x${hex(value, 8).toUpperCase()}`;
}
