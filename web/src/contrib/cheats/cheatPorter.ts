// Porting raw cheat codes from one game version to another, as Code Designer's Cheat Porter: given an EE RAM dump of
// each version (the same moment in both: same level, same menu), every address a code uses is found again in the
// target dump. Ported from Code Designer's CheatPorter (CodeDesigner.Ps2.CheatEngine), the same four strategies tried
// in order until one is certain:
//
//   S1  the bytes just before the address (48, 32, 16), found in the target; copies the source also has elsewhere
//       are dropped, the original position kept (most addresses do not move);
//   S2  the game's own code: LUI + load/store/addiu pairs that make the address, fingerprinted with the address
//       bytes masked, found in the target, and the address read back out of the matching instructions;
//   S3  a longer anchor: the nearest meaningful bytes up to 512 before the address;
//   S4  pointers: words in the source that point at the address (or a header just before it), read at the same
//       place in the target.
//
// Code types are read as CodeBreaker / GameShark raw codes, so only words holding an address are changed (serial
// writes, copies, pointer writes and multi-line conditionals keep their other lines).

export interface CheatBlock { name: string; lines: Array<{ word1: number; word2: number }> }

export interface PortedLine {
  block: number;
  line: number;
  name: string;
  original: string;
  /** The ported code, when every address in it was found. */
  ported?: string;
  found: boolean;
  method: string;
  /** 0..100. */
  confidence: number;
  ambiguous: boolean;
  /** Other places it may be (the line with each), when ambiguous. */
  candidates?: string[];
  note?: string;
  sourceAddress?: number;
  newAddress?: number;
}

export interface PortResult { lines: PortedLine[]; log: string[] }

interface Resolved { found: boolean; address: number; method: string; confidence: number; ambiguous: boolean; candidates?: number[] }
interface Planned { index: number; word1: number; word2: number; addr1: boolean; addr2: boolean; note?: string }

const WINDOWS = [48, 32, 16];
const hex = (n: number, digits = 8) => (n >>> 0).toString(16).toUpperCase().padStart(digits, '0');
const addrOf = (word: number) => word & 0x0fff_ffff;
const withAddr = (word: number, address: number) => ((word & 0xf000_0000) | (address & 0x0fff_ffff)) >>> 0;
const format = (w1: number, w2: number) => `${hex(w1)} ${hex(w2)}`;

/** Raw code lists as blocks: a line that is not two hex words names the next block. */
export function parseCheatBlocks(text: string): CheatBlock[] {
  const blocks: CheatBlock[] = [];
  let current: CheatBlock | null = null;
  for (const raw of text.replace(/\r\n?/g, '\n').split('\n')) {
    const line = raw.trim().replace(/^\$/, '');
    if (!line) { continue; }
    const code = /^([0-9a-f]{8})[\s:]+([0-9a-f]{8})$/i.exec(line);
    if (code) {
      if (!current) { current = { name: '', lines: [] }; blocks.push(current); }
      current.lines.push({ word1: parseInt(code[1], 16) >>> 0, word2: parseInt(code[2], 16) >>> 0 });
      continue;
    }
    if (/^(\/\/|#|;|%)/.test(line)) { continue; }
    current = { name: line.replace(/^[[+!]\s*|\s*[\]:]$/g, ''), lines: [] };
    blocks.push(current);
  }
  return blocks.filter(b => b.lines.length);
}

/** Which words of each line hold an address, by code type; multi-line codes take their continuation lines. */
function plan(block: CheatBlock): Planned[] {
  const lines: Planned[] = block.lines.map((l, index) => ({ index, word1: l.word1, word2: l.word2, addr1: false, addr2: false }));
  const keep = (from: number, count: number, note: string) => {
    for (let k = from; k < from + count && k < lines.length; k++) { lines[k].note = note; }
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    switch (line.word1 >>> 28) {
      case 0x3:
        line.addr2 = true;
        line.note = 'Increment/decrement: address in the second word';
        if (((line.word1 >>> 20) & 0xf) >= 5) { keep(i + 1, 1, 'Increment/decrement amount'); i += 1; }
        break;
      case 0x4:
        line.addr1 = true;
        keep(i + 1, 1, 'Serial write step/increment: copied unchanged');
        i += 1;
        break;
      case 0x5:
        line.addr1 = true;
        if (i + 1 < lines.length) { lines[i + 1].addr1 = true; lines[i + 1].note = 'Copy destination'; }
        i += 1;
        break;
      case 0x6: {
        line.addr1 = true;
        if (i + 1 >= lines.length) { break; }
        const levels = lines[i + 1].word1 & 0xffff;
        // Offset 1 sits in word 2 of the next line; the rest pack two per line.
        const extra = 1 + Math.max(0, Math.floor(levels / 2));
        keep(i + 1, extra, 'Pointer offsets: copied unchanged');
        i += extra;
        break;
      }
      case 0xb:
        line.note = 'Timer';
        break;
      case 0xe:
        line.addr2 = true;
        line.note = 'Multi-line conditional: address in the second word';
        break;
      case 0xf:
        line.addr1 = true;
        line.addr2 = true;
        line.note = 'Master code: both words are code addresses';
        break;
      default:
        line.addr1 = true;
    }
  }
  return lines;
}

// ------------------------------------------------------------------ searching

/** Every position of `needle` in `haystack`. */
export function findPattern(haystack: Uint8Array, needle: Uint8Array): number[] {
  const out: number[] = [];
  const n = needle.length;
  if (!n || n > haystack.length) { return out; }
  // Scan for the needle's rarest-looking byte (a non-zero one) natively, then compare.
  let pivot = 0;
  for (let k = 0; k < n; k++) { if (needle[k] !== 0) { pivot = k; break; } }
  const first = needle[pivot];
  const limit = haystack.length - n;
  let at = haystack.indexOf(first, pivot);
  while (at >= 0) {
    const start = at - pivot;
    if (start > limit) { break; }
    if (start >= 0) {
      let k = 0;
      while (k < n && haystack[start + k] === needle[k]) { k++; }
      if (k === n) { out.push(start); }
    }
    at = haystack.indexOf(first, at + 1);
  }
  return out;
}

/** Positions (every `step` bytes) where `pattern` matches except where `mask` is 0. */
function findMasked(haystack: Uint8Array, pattern: Uint8Array, mask: Uint8Array, step: number): number[] {
  const out: number[] = [];
  const first = mask.findIndex(m => m !== 0);
  if (first < 0 || pattern.length > haystack.length) { return out; }
  const firstValue = pattern[first];
  const limit = haystack.length - pattern.length;
  for (let i = 0; i <= limit; i += step) {
    if (haystack[i + first] !== firstValue) { continue; }
    let ok = true;
    for (let j = 0; j < pattern.length; j++) {
      if (mask[j] !== 0 && haystack[i + j] !== pattern[j]) { ok = false; break; }
    }
    if (ok) { out.push(i); }
  }
  return out;
}

const byDistance = (list: number[], origin: number) => list.sort((a, b) => Math.abs(a - origin) - Math.abs(b - origin));
const same = (a: Uint8Array, at: number, b: Uint8Array) => {
  if (at + b.length > a.length) { return false; }
  for (let k = 0; k < b.length; k++) { if (a[at + k] !== b[k]) { return false; } }
  return true;
};
const word32 = (d: Uint8Array, at: number) => (d[at] | (d[at + 1] << 8) | (d[at + 2] << 16) | (d[at + 3] << 24)) >>> 0;

function resolve(source: Uint8Array, target: Uint8Array, address: number, log: string[]): Resolved {
  const result: Resolved = { found: false, address: 0, method: '', confidence: 0, ambiguous: false };
  if (address >= source.length) {
    log.push(`    Address is outside the ${source.length >> 20} MB source dump`);
    result.method = 'Address outside source dump';
    return result;
  }
  let found = false;
  const take = (address_: number, method: string, confidence: number, candidates: number[]) => {
    if (found && confidence <= result.confidence) { return; }
    found = true;
    Object.assign(result, {
      found: true, address: address_, method, confidence, ambiguous: candidates.length > 1,
      candidates: candidates.length > 1 ? candidates.slice(0, 8) : undefined,
    });
  };

  // S1: the bytes before the address.
  for (const window of WINDOWS) {
    const start = address - window;
    if (start < 0) { log.push(`    [S1 ${window}B window] Address out of range: skipping`); continue; }
    const pattern = source.subarray(start, address);
    if (pattern.every(b => b === 0)) { log.push(`    [S1 ${window}B window] All-zero pattern: skipping`); continue; }
    const matches = findPattern(target, pattern);
    if (!matches.length) { log.push(`    [S1] HexPattern-${window}: no match`); continue; }
    const useful = matches.filter(m => m === start || !same(source, m, pattern));
    if (!useful.length) { log.push(`    [S1] HexPattern-${window}: only copies present in both dumps: skipping`); continue; }
    byDistance(useful, start);
    const confidence = useful.length > 1 ? Math.max(20, 100 - (useful.length - 1) * 25) : 100;
    take(useful[0] + window, `HexPattern-${window}${useful.length < matches.length ? '-filtered' : ''}`, confidence, useful.map(m => m + window));
    log.push(useful.length > 1
      ? `    [S1] HexPattern-${window}: ${useful.length} candidates, best 0x${hex(useful[0] + window, 6)}`
      : `    [S1] HexPattern-${window}: unique match → 0x${hex(useful[0] + window, 6)} ✓`);
    break;
  }

  // S2: the code that makes the address.
  if (!found || result.confidence < 100) {
    const refs = codeReferences(source, address, log);
    if (!refs.length) { log.push('    [S2] No direct MIPS code references found'); }
    for (const ref of refs) {
      const before = Math.min(ref.lui, 32);
      const after = Math.min(source.length - ref.use, 16);
      const start = ref.lui - before;
      const length = ref.use + after - start;
      if (length <= 0 || start + length > source.length) { continue; }
      const fingerprint = source.subarray(start, start + length);
      const mask = new Uint8Array(length).fill(0xff);
      const useAt = ref.use - start;
      const luiAt = ref.lui - start;
      mask[useAt] = 0; mask[useAt + 1] = 0; mask[luiAt] = 0; mask[luiAt + 1] = 0;
      const matches = findMasked(target, fingerprint, mask, 4);
      if (!matches.length) { log.push(`    [S2] Fingerprint-${length}B: no match`); continue; }
      const candidates: number[] = [];
      for (const m of matches) {
        const low = target[m + useAt] | (target[m + useAt + 1] << 8);
        const high = target[m + luiAt] | (target[m + luiAt + 1] << 8);
        const next = (((high << 16) + ((low << 16) >> 16)) >>> 0) & 0x1fff_ffff;
        if (next > 0 && next < target.length && !candidates.includes(next)) { candidates.push(next); }
      }
      if (!candidates.length) { continue; }
      byDistance(candidates, address);
      const confidence = candidates.length > 1 ? Math.max(40, 100 - (candidates.length - 1) * 30) : 100;
      take(candidates[0], `CodeRef-${length}B`, confidence, candidates);
      log.push(candidates.length > 1 ? `    [S2] Fingerprint-${length}B: ${candidates.length} candidates, best 0x${hex(candidates[0], 6)}` : `    [S2] Fingerprint-${length}B: unique match → 0x${hex(candidates[0], 6)} ✓`);
      if (result.confidence === 100) { break; }
    }
  }

  // S3: a longer anchor before it.
  if (!found || result.confidence < 100) {
    for (let back = 8; back <= 512; back += 4) {
      const start = address - back;
      if (start < 0) { break; }
      const pattern = source.subarray(start, address);
      let nonZero = 0;
      for (const b of pattern) { if (b) { nonZero++; } }
      if (nonZero < 4) { continue; }
      const raw = findPattern(target, pattern);
      if (!raw.length) { continue; }
      const dynamic = raw.filter(m => m === start || !same(source, m, pattern));
      if (!dynamic.length) { continue; }
      byDistance(dynamic, start);
      const confidence = dynamic.length === 1 ? 100 : Math.max(20, 100 - (dynamic.length - 1) * 25);
      log.push(`    [S3] AnchorSearch-${back}B: ${dynamic.length} dynamic candidate(s)`);
      take(dynamic[0] + back, `AnchorSearch-${back}B`, confidence, dynamic.map(m => m + back));
      break;
    }
  }

  // S4: pointers to it.
  if (!found || result.confidence < 100) {
    const refs: Array<[number, number]> = [[address, 0]];
    for (let back = 4; back <= 64 && refs.length < 4; back += 4) {
      const at = address - back;
      if (at < 0 || at + 4 > source.length) { break; }
      if (word32(source, at) !== 0) { refs.push([at, back]); }
    }
    const seen = new Set<number>();
    const candidates: Array<{ address: number; confidence: number; method: string }> = [];
    for (const [value, header] of refs) {
      const needle = Uint8Array.of(value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, (value >>> 24) & 0xff);
      const places = findPattern(source, needle);
      if (!places.length || places.length > 32) { continue; }
      log.push(`    [S4] Found ${places.length} pointer(s) to 0x${hex(value, 1)} (hdrOffset=${header})`);
      for (const at of places) {
        if (at + 4 > target.length) { continue; }
        const pointer = word32(target, at);
        if (!pointer) { continue; }
        const next = pointer + header;
        if (next <= 0 || next >= target.length || seen.has(next)) { continue; }
        seen.add(next);
        candidates.push({ address: next, confidence: places.length === 1 ? 100 : Math.max(30, 100 - (places.length - 1) * 10), method: `PtrScan-hdr${header}` });
      }
    }
    candidates.sort((a, b) => b.confidence - a.confidence || Math.abs(a.address - address) - Math.abs(b.address - address));
    if (candidates.length) {
      take(candidates[0].address, candidates[0].method, candidates[0].confidence, candidates.map(c => c.address));
    } else {
      log.push('    [S4] No pointer match found');
    }
  }

  if (!result.found) { result.method = 'No match: all strategies exhausted'; }
  return result;
}

/** LUI + load/store/addiu pairs in the source that make `address` (user, KSEG0, KSEG1). */
function codeReferences(source: Uint8Array, address: number, log: string[]): Array<{ lui: number; use: number }> {
  const refs: Array<{ lui: number; use: number }> = [];
  for (const base of [0, 0x8000_0000, 0xa000_0000]) {
    const v = (base + address) >>> 0;
    const low = v & 0xffff;
    // Assemblers add one to LUI when the low half is negative.
    const lui = (((v >>> 16) & 0xffff) + (low >= 0x8000 ? 1 : 0)) & 0xffff;
    for (let i = 0; i <= source.length - 4 && refs.length < 8; i += 4) {
      if (source[i] !== (lui & 0xff) || source[i + 1] !== (lui >>> 8) || source[i + 3] !== 0x3c) { continue; }
      const limit = Math.min(source.length - 4, i + 256);
      for (let j = i + 4; j <= limit; j += 4) {
        if (source[j] !== (low & 0xff) || source[j + 1] !== (low >>> 8)) { continue; }
        const op = source[j + 3] >>> 2;
        if ((op >= 0x08 && op <= 0x0f) || (op >= 0x20 && op <= 0x2f)) {
          refs.push({ lui: i, use: j });
          log.push(`    [S2]   Found: LUI@0x${hex(i, 1)} + ref@0x${hex(j, 1)} (vbase=0x${hex(base)})`);
        }
        break;
      }
    }
    if (refs.length >= 8) { break; }
  }
  return refs;
}

/** Ports `blocks` from the `source` dump's addresses to the `target` dump's. */
export function portCheats(source: Uint8Array, target: Uint8Array, blocks: CheatBlock[], progress?: (done: number, total: number) => void): PortResult {
  const log: string[] = [];
  const plans = blocks.map(plan);
  const unique = new Set<number>();
  for (const p of plans) {
    for (const l of p) {
      if (l.addr1) { unique.add(addrOf(l.word1)); }
      if (l.addr2) { unique.add(addrOf(l.word2)); }
    }
  }
  const total = blocks.reduce((n, b) => n + b.lines.length, 0);
  log.push(`${total} code line${total === 1 ? '' : 's'} in ${blocks.length} block${blocks.length === 1 ? '' : 's'}, ${unique.size} unique address${unique.size === 1 ? '' : 'es'} to resolve.`, '');
  const cache = new Map<number, Resolved>();
  let done = 0;
  for (const address of unique) {
    log.push(`Resolving 0x${hex(address, 6)}…`);
    cache.set(address, resolve(source, target, address, log));
    log.push('');
    progress?.(++done, unique.size);
  }
  const lines: PortedLine[] = [];
  blocks.forEach((block, b) => {
    log.push(`--- ${block.name || '(unnamed)'} ---`);
    for (const line of plans[b]) {
      const original = format(line.word1, line.word2);
      const base: PortedLine = { block: b, line: line.index, name: block.name, original, found: true, method: 'Unchanged', confidence: 100, ambiguous: false, note: line.note };
      if (!line.addr1 && !line.addr2) {
        lines.push({ ...base, ported: original });
        log.push(`  ${original} → unchanged (${line.note})`);
        continue;
      }
      const first = line.addr1 ? cache.get(addrOf(line.word1))! : undefined;
      const second = line.addr2 ? cache.get(addrOf(line.word2))! : undefined;
      const primary = (first ?? second)!;
      const out: PortedLine = {
        ...base,
        sourceAddress: addrOf(line.addr1 ? line.word1 : line.word2),
        found: (first?.found ?? true) && (second?.found ?? true),
        method: first && second ? `${first.method} + ${second.method}` : primary.method,
        confidence: Math.min(first?.confidence ?? 100, second?.confidence ?? 100),
        ambiguous: !!(first?.ambiguous || second?.ambiguous),
      };
      if (out.found) {
        const w1 = first ? withAddr(line.word1, first.address) : line.word1;
        const w2 = second ? withAddr(line.word2, second.address) : line.word2;
        out.ported = format(w1, w2);
        out.newAddress = primary.address;
        if (primary.ambiguous && primary.candidates) {
          out.candidates = primary.candidates.map(a => (first ? format(withAddr(line.word1, a), w2) : format(w1, withAddr(line.word2, a))));
        }
        log.push(`  ${original} → ${out.ported}  (confidence ${out.confidence}%, method: ${out.method})`);
      } else {
        log.push(`  ${original} → NOT FOUND`);
      }
      lines.push(out);
    }
    log.push('');
  });
  log.push(`Complete: ${lines.filter(l => l.found).length}/${lines.length} codes ported.`);
  return { lines, log };
}

/** The ported list as text: each block's name, then its codes (unported ones kept, marked). */
export function portedText(blocks: CheatBlock[], lines: PortedLine[]): string {
  return blocks.map((block, b) => {
    const codes = lines.filter(l => l.block === b).map(l => (l.found ? l.ported! : `${l.original}  // not found`));
    return [block.name, ...codes].filter(Boolean).join('\n');
  }).join('\n\n');
}
