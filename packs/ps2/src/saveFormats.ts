// PS2 save files from the other tools that copy saves off a memory card, read into one save (a folder of files) that
// a card imports: .psu (EMS / uLaunchELF), .max (Action Replay Max: LZARI-compressed), .cbs (CodeBreaker: RC4, then
// zlib), .sps and .xps (SharkPort / X-Port) and .psv (the PS3's exports of PS2 saves). Each is told by its first
// bytes, whatever the file is called. The layouts follow mymc+ (save/format_*.py, GPL-3.0).

import { MemoryCardError, readPsu, readTod, type PsuSave } from './memcard';

export interface SaveFormat { id: string; name: string; extensions: string[] }

/** The save files Import offers. */
export const SAVE_FORMATS: SaveFormat[] = [
  { id: 'psu', name: 'EMS / uLaunchELF', extensions: ['psu'] },
  { id: 'max', name: 'Action Replay Max', extensions: ['max'] },
  { id: 'cbs', name: 'CodeBreaker', extensions: ['cbs'] },
  { id: 'sps', name: 'SharkPort / X-Port', extensions: ['sps', 'xps'] },
  { id: 'psv', name: 'PS3 export', extensions: ['psv'] },
];

const u16 = (b: Uint8Array, o: number) => b[o] | (b[o + 1] << 8);
const u32 = (b: Uint8Array, o: number) => (b[o] | (b[o + 1] << 8) | (b[o + 2] << 16) | (b[o + 3] << 24)) >>> 0;
const DIR = 0x0020;
const FILE = 0x0010;
const FILE_MODE = 0x8417;

/** A zero-terminated ASCII name. */
function name(b: Uint8Array, o: number, length: number): string {
  let s = '';
  for (let i = 0; i < length && b[o + i]; i++) { s += String.fromCharCode(b[o + i]); }
  return s;
}

/** A time, or now when the field is empty (some tools leave it so). */
function time(b: Uint8Array, o: number): Date {
  const t = readTod(b, o);
  return t.getTime() ? t : new Date();
}

class Reader {
  at = 0;
  constructor(readonly b: Uint8Array, readonly what: string) {}
  take(n: number): Uint8Array {
    if (n < 0 || this.at + n > this.b.length) { throw new MemoryCardError(`This ${this.what} file ends early.`); }
    const s = this.b.subarray(this.at, this.at + n);
    this.at += n;
    return s;
  }
  u32(): number { return u32(this.take(4), 0); }
}

const MAGIC = {
  max: 'Ps2PowerSave',
  cbs: 'CFU\0',
  sps: '\x0d\0\0\0SharkPortSave',
  psv: '\0VSP',
};

const startsWith = (b: Uint8Array, magic: string) => b.length >= magic.length && [...magic].every((c, i) => b[i] === c.charCodeAt(0));

/** The format of a save file, from its first bytes; undefined when it is none of them. */
export function saveFormatOf(bytes: Uint8Array): string | undefined {
  if (startsWith(bytes, MAGIC.max)) { return 'max'; }
  if (startsWith(bytes, MAGIC.cbs)) { return 'cbs'; }
  if (startsWith(bytes, MAGIC.sps)) { return 'sps'; }
  if (startsWith(bytes, MAGIC.psv)) { return 'psv'; }
  // A .psu starts with its folder's directory entry.
  if (bytes.length >= 512 * 3 && (u16(bytes, 0) & DIR) && bytes[0x40]) { return 'psu'; }
  return undefined;
}

/** Reads a save file of any of the formats. */
export async function readSave(bytes: Uint8Array): Promise<PsuSave> {
  switch (saveFormatOf(bytes)) {
    case 'max': return readMax(bytes);
    case 'cbs': return readCbs(bytes);
    case 'sps': return readSharkPort(bytes);
    case 'psv': return readPsv(bytes);
    case 'psu': return readPsu(bytes);
    default: throw new MemoryCardError('This is not a PS2 save file (.psu, .max, .cbs, .sps, .xps or .psv).');
  }
}

// ------------------------------------------------------------------ Action Replay Max (.max)

export function readMax(bytes: Uint8Array): PsuSave {
  const r = new Reader(bytes, '.max');
  const head = r.take(0x5c);
  const folder = name(head, 16, 32);
  const compressedLength = u32(head, 80);
  const files = u32(head, 84);
  const length = u32(head, 88);
  // Some saves give the uncompressed size where the compressed one belongs.
  const body = compressedLength === length ? bytes.subarray(0x5c) : r.take(compressedLength - 4);
  const data = lzariDecode(body, length);
  const now = new Date();
  const out: PsuSave = { name: folder, created: now, modified: now, files: [] };
  let at = 0;
  for (let i = 0; i < files; i++) {
    if (at + 36 > data.length) { throw new MemoryCardError('This .max file ends early.'); }
    const size = u32(data, at);
    const file = name(data, at + 4, 32);
    at += 36;
    if (at + size > data.length) { throw new MemoryCardError(`${file} in the .max is cut short.`); }
    out.files.push({ name: file, data: data.slice(at, at + size), created: now, modified: now });
    at += size;
    at = Math.ceil((at + 8) / 16) * 16 - 8;
  }
  return out;
}

const HIST_LEN = 4096;
const MIN_MATCH = 3;
const MAX_MATCH = 60;
const Q1 = 1 << 15;
const Q2 = Q1 * 2;
const Q3 = Q1 * 3;
const Q4 = Q1 * 4;
const MAX_CUM = Q1 - 1;
const MAX_CHAR = 256 + MAX_MATCH - MIN_MATCH + 1;

/** Okumura's LZARI (a 4 KiB window, adaptive arithmetic coding of characters and match positions), as .max uses. */
export function lzariDecode(src: Uint8Array, length: number): Uint8Array {
  let bit = 0;
  const next = () => {
    const byte = bit >> 3;
    const v = byte < src.length ? (src[byte] >> (7 - (bit & 7))) & 1 : 0;
    bit++;
    return v;
  };
  // The character model: cumulative frequencies kept ascending (symCum[MAX_CHAR] is the total).
  const symCum = Array.from({ length: MAX_CHAR + 1 }, (_, i) => i);
  const symFreq = [0, ...new Array<number>(MAX_CHAR).fill(1)];
  const symbolToChar = [0, ...Array.from({ length: MAX_CHAR }, (_, i) => i)];
  const positionCum = new Array<number>(HIST_LEN + 1).fill(0);
  for (let i = HIST_LEN, a = 0; i > 0; i--) { a += Math.floor(10000 / (200 + i)); positionCum[i - 1] = a; }

  let low = 0;
  let high = Q4;
  let code = 0;
  for (let i = 0; i < 17; i++) { code = code * 2 + next(); }

  const renormalize = () => {
    for (;;) {
      if (low < Q2) {
        if (low < Q1 || high > Q3) {
          if (high > Q2) { return; }
        } else { low -= Q1; code -= Q1; high -= Q1; }
      } else { low -= Q2; code -= Q2; high -= Q2; }
      low *= 2; high *= 2; code = code * 2 + next();
    }
  };

  const updateModel = (symbol: number) => {
    if (symCum[MAX_CHAR] >= MAX_CUM) {
      let c = 0;
      for (let i = MAX_CHAR; i > 0; i--) {
        symCum[MAX_CHAR - i] = c;
        const a = (symFreq[i] + 1) >> 1;
        symFreq[i] = a;
        c += a;
      }
      symCum[MAX_CHAR] = c;
    }
    const freq = symFreq[symbol];
    let to = symbol;
    while (symFreq[to - 1] === freq) { to--; }
    if (to !== symbol) {
      const swap = symbolToChar[to];
      symbolToChar[to] = symbolToChar[symbol];
      symbolToChar[symbol] = swap;
    }
    symFreq[to] = freq + 1;
    for (let i = MAX_CHAR - to + 1; i <= MAX_CHAR; i++) { symCum[i]++; }
  };

  const decodeChar = () => {
    const range = high - low;
    const total = symCum[MAX_CHAR];
    const n = Math.floor(((code - low + 1) * total - 1) / range);
    // The first index from 1 whose cumulative count is above n.
    let lo = 1;
    let hi = MAX_CHAR + 1;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (symCum[mid] <= n) { lo = mid + 1; } else { hi = mid; } }
    const i = lo;
    high = low + Math.floor(symCum[i] * range / total);
    low += Math.floor(symCum[i - 1] * range / total);
    const symbol = MAX_CHAR + 1 - i;
    renormalize();
    const char = symbolToChar[symbol];
    updateModel(symbol);
    return char;
  };

  const decodePosition = () => {
    const range = high - low;
    const total = positionCum[0];
    const x = Math.floor(((code - low + 1) * total - 1) / range);
    // positionCum is descending: the first index from 1 whose count is at most x, less one.
    let c = 1;
    let s = HIST_LEN;
    for (;;) {
      const a = (s + c) >> 1;
      if (positionCum[a] <= x) { s = a; } else { c = a + 1; }
      if (c >= s) { break; }
    }
    const pos = c - 1;
    high = low + Math.floor(positionCum[pos] * range / total);
    low += Math.floor(positionCum[pos + 1] * range / total);
    renormalize();
    return pos;
  };

  const out = new Uint8Array(length);
  const history = new Uint8Array(HIST_LEN).fill(0x20, 0, HIST_LEN - MAX_MATCH);
  let hist = HIST_LEN - MAX_MATCH;
  let at = 0;
  while (at < length) {
    const char = decodeChar();
    if (char < 0x100) {
      out[at++] = char;
      history[hist] = char;
      hist = (hist + 1) % HIST_LEN;
      continue;
    }
    const pos = decodePosition();
    const base = (hist - pos - 1 + HIST_LEN) % HIST_LEN;
    for (let k = 0; k < char - 0x100 + MIN_MATCH && at < length; k++) {
      const v = history[(base + k) % HIST_LEN];
      out[at++] = v;
      history[hist] = v;
      hist = (hist + 1) % HIST_LEN;
    }
  }
  return out;
}

// ------------------------------------------------------------------ CodeBreaker (.cbs)

/** The RC4 state CodeBreaker saves are encrypted with (used as the permutation itself, with no key schedule). */
const CBS_RC4: number[] = [
  0x5f, 0x1f, 0x85, 0x6f, 0x31, 0xaa, 0x3b, 0x18, 0x21, 0xb9, 0xce, 0x1c, 0x07, 0x4c, 0x9c, 0xb4,
  0x81, 0xb8, 0xef, 0x98, 0x59, 0xae, 0xf9, 0x26, 0xe3, 0x80, 0xa3, 0x29, 0x2d, 0x73, 0x51, 0x62,
  0x7c, 0x64, 0x46, 0xf4, 0x34, 0x1a, 0xf6, 0xe1, 0xba, 0x3a, 0x0d, 0x82, 0x79, 0x0a, 0x5c, 0x16,
  0x71, 0x49, 0x8e, 0xac, 0x8c, 0x9f, 0x35, 0x19, 0x45, 0x94, 0x3f, 0x56, 0x0c, 0x91, 0x00, 0x0b,
  0xd7, 0xb0, 0xdd, 0x39, 0x66, 0xa1, 0x76, 0x52, 0x13, 0x57, 0xf3, 0xbb, 0x4e, 0xe5, 0xdc, 0xf0,
  0x65, 0x84, 0xb2, 0xd6, 0xdf, 0x15, 0x3c, 0x63, 0x1d, 0x89, 0x14, 0xbd, 0xd2, 0x36, 0xfe, 0xb1,
  0xca, 0x8b, 0xa4, 0xc6, 0x9e, 0x67, 0x47, 0x37, 0x42, 0x6d, 0x6a, 0x03, 0x92, 0x70, 0x05, 0x7d,
  0x96, 0x2f, 0x40, 0x90, 0xc4, 0xf1, 0x3e, 0x3d, 0x01, 0xf7, 0x68, 0x1e, 0xc3, 0xfc, 0x72, 0xb5,
  0x54, 0xcf, 0xe7, 0x41, 0xe4, 0x4d, 0x83, 0x55, 0x12, 0x22, 0x09, 0x78, 0xfa, 0xde, 0xa7, 0x06,
  0x08, 0x23, 0xbf, 0x0f, 0xcc, 0xc1, 0x97, 0x61, 0xc5, 0x4a, 0xe6, 0xa0, 0x11, 0xc2, 0xea, 0x74,
  0x02, 0x87, 0xd5, 0xd1, 0x9d, 0xb7, 0x7e, 0x38, 0x60, 0x53, 0x95, 0x8d, 0x25, 0x77, 0x10, 0x5e,
  0x9b, 0x7f, 0xd8, 0x6e, 0xda, 0xa2, 0x2e, 0x20, 0x4f, 0xcd, 0x8f, 0xcb, 0xbe, 0x5a, 0xe0, 0xed,
  0x2c, 0x9a, 0xd4, 0xe2, 0xaf, 0xd0, 0xa9, 0xe8, 0xad, 0x7a, 0xbc, 0xa8, 0xf2, 0xee, 0xeb, 0xf5,
  0xa6, 0x99, 0x28, 0x24, 0x6c, 0x2b, 0x75, 0x5d, 0xf8, 0xd3, 0x86, 0x17, 0xfb, 0xc0, 0x7b, 0xb3,
  0x58, 0xdb, 0xc7, 0x4b, 0xff, 0x04, 0x50, 0xe9, 0x88, 0x69, 0xc9, 0x2a, 0xab, 0xfd, 0x5b, 0x1b,
  0x8a, 0xd9, 0xec, 0x27, 0x44, 0x0e, 0x33, 0xc8, 0x6b, 0x93, 0x32, 0x48, 0xb6, 0x30, 0x43, 0xa5,
];

/** RC4 from a given state (encrypting and decrypting are the same). */
export function cbsCrypt(data: Uint8Array): Uint8Array {
  const s = CBS_RC4.slice();
  const out = data.slice();
  let j = 0;
  for (let k = 0; k < out.length; k++) {
    const i = (k + 1) & 0xff;
    j = (j + s[i]) & 0xff;
    [s[i], s[j]] = [s[j], s[i]];
    out[k] ^= s[(s[i] + s[j]) & 0xff];
  }
  return out;
}

async function inflate(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([data as BlobPart]).stream().pipeThrough(new DecompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

export async function readCbs(bytes: Uint8Array): Promise<PsuSave> {
  const r = new Reader(bytes, '.cbs');
  r.take(8);
  const headerLength = r.u32();
  if (headerLength < 92 + 32 || headerLength > bytes.length) { throw new MemoryCardError('This .cbs file\'s header is too short.'); }
  const head = bytes.subarray(0, headerLength);
  const folder = name(head, 20, 32);
  const created = time(head, 52);
  const modified = time(head, 60);
  let body: Uint8Array;
  try { body = await inflate(cbsCrypt(bytes.subarray(headerLength))); } catch {
    throw new MemoryCardError('This .cbs file\'s data does not unpack.');
  }
  const out: PsuSave = { name: folder, created, modified, files: [] };
  for (let at = 0; at < body.length;) {
    if (at + 64 > body.length) { throw new MemoryCardError('This .cbs file ends early.'); }
    const size = u32(body, at + 16);
    const mode = u16(body, at + 20);
    const file = name(body, at + 32, 32);
    if (!(mode & FILE)) { throw new MemoryCardError(`${folder} has a folder inside it; only files can be imported.`); }
    if (at + 64 + size > body.length) { throw new MemoryCardError(`${file} in the .cbs is cut short.`); }
    out.files.push({ name: file, data: body.slice(at + 64, at + 64 + size), created: time(body, at), modified: time(body, at + 8) });
    at += 64 + size;
  }
  return out;
}

// ------------------------------------------------------------------ SharkPort / X-Port (.sps, .xps)

export function readSharkPort(bytes: Uint8Array): PsuSave {
  const r = new Reader(bytes, 'SharkPort');
  r.take(17 + 4);
  for (let i = 0; i < 3; i++) { r.take(r.u32()); } // folder name, date, comment
  r.u32(); // the length of what follows
  const entry = () => {
    const at = r.at;
    const headerLength = u16(r.take(2), 0);
    if (headerLength < 98) { throw new MemoryCardError('This SharkPort file has a header too short.'); }
    r.at = at;
    const h = r.take(headerLength);
    // Modes are stored byte-swapped.
    const mode = (h[0x4e] << 8) | h[0x4f];
    return { name: name(h, 2, 64), length: u32(h, 66), mode, created: time(h, 82), modified: time(h, 90) };
  };
  const dir = entry();
  if (!(dir.mode & DIR) || dir.length < 2) { throw new MemoryCardError('This SharkPort file\'s folder entry is broken.'); }
  const out: PsuSave = { name: dir.name, created: dir.created, modified: dir.modified, files: [] };
  for (let i = 0; i < dir.length - 2; i++) {
    const f = entry();
    if (!(f.mode & FILE)) { throw new MemoryCardError(`${dir.name} has a folder inside it; only files can be imported.`); }
    out.files.push({ name: f.name, data: r.take(f.length).slice(), created: f.created, modified: f.modified });
  }
  return out;
}

// ------------------------------------------------------------------ PS3 exports (.psv)

export function readPsv(bytes: Uint8Array): PsuSave {
  const r = new Reader(bytes, '.psv');
  const head = r.take(64);
  if (u32(head, 4) !== 0) { throw new MemoryCardError('This .psv file is a version this does not read.'); }
  const type = u32(head, 60);
  if (type === 1) { throw new MemoryCardError('This .psv holds a PS1 save; only PS2 saves go on a PS2 memory card.'); }
  if (type !== 2) { throw new MemoryCardError('This .psv holds neither a PS1 nor a PS2 save.'); }
  const count = u32(r.take(40), 36);
  const info = () => {
    const b = r.take(56);
    return { created: time(b, 0), modified: time(b, 8), size: u32(b, 16), mode: u32(b, 20), name: name(b, 24, 32) };
  };
  const dir = info();
  if (!(dir.mode & DIR)) { throw new MemoryCardError('This .psv file\'s folder entry is broken.'); }
  const entries = Array.from({ length: count }, () => ({ ...info(), offset: r.u32() }));
  const out: PsuSave = { name: dir.name, created: dir.created, modified: dir.modified, files: [] };
  for (const e of entries) {
    if (e.mode & DIR) { throw new MemoryCardError(`${dir.name} has a folder inside it; only files can be imported.`); }
    if (e.offset + e.size > bytes.length) { throw new MemoryCardError(`${e.name} in the .psv is cut short.`); }
    out.files.push({ name: e.name, data: bytes.slice(e.offset, e.offset + e.size), created: e.created, modified: e.modified });
  }
  return out;
}

// ------------------------------------------------------------------ a folder of files

/** A save from a folder on disk (a save copied off a folder card or a USB stick): its files, as they are. */
export function saveFromFiles(folder: string, files: Array<{ name: string; data: Uint8Array }>): PsuSave {
  const now = new Date();
  const kept = files.filter(f => !f.name.startsWith('_pcsx2_'));
  if (!kept.length) { throw new MemoryCardError(`${folder} has no files to import.`); }
  return { name: folder, created: now, modified: now, files: kept.map(f => ({ ...f, created: now, modified: now })) };
}

/** For the tests: the mode a file entry gets. */
export const FILE_ENTRY_MODE = FILE_MODE;
