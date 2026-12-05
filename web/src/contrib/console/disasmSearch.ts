// What the Disassembly editor's search finds, as Code Designer's search panel: byte patterns ("0x12 34 ?? CD"),
// strings, instructions that refer to an address, and text or regular expressions in the listing. The listing is
// loaded a window at a time, so searches run over memory the editor reads in chunks; these are the pure parts.

import type { Region, TargetDescription } from './cdp';

export type SearchMode = 'text' | 'bytes' | 'string' | 'regex' | 'refs';

/** The modes in Code Designer's order, with its labels. */
export const SEARCH_MODES: ReadonlyArray<{ id: SearchMode; label: string; title: string; placeholder: string }> = [
  { id: 'text', label: 'Aa', title: 'Text in the listing', placeholder: 'Search text' },
  { id: 'bytes', label: '0x', title: 'Byte pattern (?? matches any byte)', placeholder: 'Byte pattern: 0x12 34 ?? CD' },
  { id: 'string', label: '"ab"', title: 'String (ASCII/UTF-8, case-sensitive)', placeholder: 'String in memory' },
  { id: 'regex', label: '.*', title: 'Regular expression over the listing', placeholder: 'Regular expression' },
  { id: 'refs', label: 'ref', title: 'Instructions and pointers that refer to an address', placeholder: 'Target address (hex): 0x00100000' },
];

/** A byte pattern: each byte, or null where any byte matches. Null when the text is not one. */
export function parseBytePattern(text: string): Array<number | null> | null {
  const cleaned = text.trim().replace(/^0x/i, '').replace(/[\s,]+/g, ' ');
  if (!cleaned) { return null; }
  // "12 34 AB" or "1234AB", with ?? wildcards in either.
  const tokens = cleaned.includes(' ') ? cleaned.split(' ').map(t => t.replace(/^0x/i, '')) : cleaned.match(/.{1,2}/g) ?? [];
  const bytes: Array<number | null> = [];
  for (const t of tokens) {
    if (t === '??' || t === '?') { bytes.push(null); continue; }
    if (!/^[0-9a-f]{1,2}$/i.test(t)) { return null; }
    bytes.push(parseInt(t, 16));
  }
  return bytes.length && bytes.some(b => b !== null) ? bytes : null;
}

/** Offsets in `data` where `pattern` matches, at most `limit`. */
export function findPattern(data: Uint8Array, pattern: ReadonlyArray<number | null>, limit = Infinity): number[] {
  const found: number[] = [];
  const anchor = pattern.findIndex(b => b !== null);
  const first = pattern[anchor] as number;
  const end = data.length - pattern.length;
  for (let i = data.indexOf(first, anchor) - anchor; i >= 0 && i <= end && found.length < limit; i = data.indexOf(first, i + anchor + 1) - anchor) {
    let k = 0;
    while (k < pattern.length && (pattern[k] === null || data[i + k] === pattern[k])) { k++; }
    if (k === pattern.length) { found.push(i); }
  }
  return found;
}

/** A string's UTF-8 bytes as a pattern. */
export function stringPattern(text: string): number[] | null {
  return text ? [...new TextEncoder().encode(text)] : null;
}

const word = (data: Uint8Array, at: number) => (data[at] | (data[at + 1] << 8) | (data[at + 2] << 16) | (data[at + 3] << 24)) >>> 0;
/** How far after a `lui` its low half is looked for. */
const LUI_REACH = 8;

/**
 * Addresses (from `base`) of what refers to `target` in MIPS code and data: `j`/`jal` to it, words holding it
 * (pointers), and `lui` with an `addiu`/`ori`/load/store on the same register a few instructions later that build it.
 */
export function findRefs(data: Uint8Array, base: number, target: number, limit = Infinity): number[] {
  const found: number[] = [];
  const t = target >>> 0;
  const hi = (t + 0x8000) >>> 16; // the lui half for a sign-extended low half
  for (let at = (4 - (base & 3)) & 3; at + 4 <= data.length && found.length < limit; at += 4) {
    const w = word(data, at);
    const pc = (base + at) >>> 0;
    const op = w >>> 26;
    if (w === t && t !== 0) { found.push(pc); continue; }
    if ((op === 2 || op === 3) && ((((pc + 4) & 0xf0000000) | ((w & 0x03ffffff) << 2)) >>> 0) === t) { found.push(pc); continue; }
    if (op !== 0x0f) { continue; }
    // lui rt, imm: look for the instruction completing the address.
    const rt = (w >>> 16) & 0x1f;
    const upper = w & 0xffff;
    if (upper !== hi && upper !== t >>> 16) { continue; }
    for (let k = 1; k <= LUI_REACH && at + 4 * k + 4 <= data.length; k++) {
      const next = word(data, at + 4 * k);
      const nop = next >>> 26;
      const rs = (next >>> 21) & 0x1f;
      if (rs !== rt) { continue; }
      const imm = next & 0xffff;
      const signed = ((upper << 16) + ((imm ^ 0x8000) - 0x8000)) >>> 0;
      const ored = ((upper << 16) | imm) >>> 0;
      // addiu/daddiu, and loads and stores (lb..sq, lwc1/swc1, lqc2/sqc2), add the sign-extended half; ori ors it.
      const adds = nop === 0x09 || nop === 0x19 || (nop >= 0x1e && nop <= 0x3f && nop !== 0x2f);
      if ((adds && signed === t) || (nop === 0x0d && ored === t)) { found.push(pc); break; }
    }
  }
  return found;
}

/** A line as the text and regex searches see it where the emulator cannot search: address, label, instruction
 *  ("mnemonic operands", one space apart, as Code.Search sees it) and comment. */
export function lineText(address: number, label: string, instruction: string, comment: string): string {
  return `${address.toString(16).padStart(8, '0')} ${label} ${instruction} ${comment}`;
}

/** How far past a label with no size the listing still names an address after it ("name+0x40"), as labelNear. */
export const LABEL_REACH = 0x1000;

/** Where the stretch labels[k] names ends: the next label, its size or LABEL_REACH, whichever is first. The listing
 *  names a branch target by the label below it within that stretch, so a search for the name finds those branches. */
export function labelEnd(labels: ReadonlyArray<{ address: number; size?: number }>, k: number): number {
  const own = labels[k].address + (labels[k].size ?? LABEL_REACH);
  return k + 1 < labels.length ? Math.min(own, labels[k + 1].address) : own;
}

/** A matcher for the text modes, or an error for a bad regular expression. */
export function textMatcher(mode: 'text' | 'regex', query: string): ((line: string) => boolean) | { error: string } {
  if (mode === 'text') {
    const q = query.toLowerCase();
    return line => line.toLowerCase().includes(q);
  }
  try {
    const re = new RegExp(query);
    return line => re.test(line);
  } catch (e) {
    return { error: (e as Error).message };
  }
}

/** The range a search covers: the top-level region of the code space holding `address` (EE RAM through kuseg, say),
 *  or the whole space when it is memory. Undefined where nothing searchable is. */
export function searchRange(d: TargetDescription, spaceId: string, address: number): { start: number; length: number; name: string } | undefined {
  const space = d.spaces.find(s => s.id === spaceId);
  if (!space) { return undefined; }
  if (space.kind === 'SPACE_KIND_MEMORY') { return { start: space.base, length: space.size, name: space.name }; }
  const region = space.regions.find((r: Region) => address >= r.start && address < r.start + r.length);
  // Memory a region mirrors, RAM and ROM are searchable (the DS's buses say only RAM); I/O blocks and devices are not.
  const searchable = region && (region.mirror_of || region.kind === 'REGION_KIND_RAM' || region.kind === 'REGION_KIND_ROM');
  return searchable ? { start: region.start, length: region.length, name: region.name } : undefined;
}
