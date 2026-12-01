// Joker codes (button activators): a cheat that only applies while a button combination is held, by comparing the
// game's copy of the pad word with the combination. The pad word has one bit per button, and most games keep it
// active-low (a pressed button reads 0), some active-high, a few byte-swapped.

export type PadButton =
  | 'select' | 'l3' | 'r3' | 'start' | 'up' | 'right' | 'down' | 'left'
  | 'l2' | 'r2' | 'l1' | 'r1' | 'triangle' | 'circle' | 'cross' | 'square';

/** Each button's bit in the PS2 pad word. */
export const PAD_BIT: Record<PadButton, number> = {
  select: 0x0001, l3: 0x0002, r3: 0x0004, start: 0x0008, up: 0x0010, right: 0x0020, down: 0x0040, left: 0x0080,
  l2: 0x0100, r2: 0x0200, l1: 0x0400, r1: 0x0800, triangle: 0x1000, circle: 0x2000, cross: 0x4000, square: 0x8000,
};

/** The order combos are shown in: shoulders, d-pad, face buttons, select/start, stick presses. */
export const PAD_ORDER: readonly PadButton[] = [
  'l1', 'l2', 'r1', 'r2', 'up', 'down', 'left', 'right', 'triangle', 'circle', 'cross', 'square', 'select', 'start', 'l3', 'r3',
];

export const PAD_LABEL: Record<PadButton, string> = {
  l1: 'L1', l2: 'L2', r1: 'R1', r2: 'R2', up: 'Up', down: 'Down', left: 'Left', right: 'Right',
  triangle: 'Triangle', circle: 'Circle', cross: 'X', square: 'Square', select: 'Select', start: 'Start', l3: 'L3', r3: 'R3',
};

export function isPadButton(id: string): id is PadButton {
  return id in PAD_BIT;
}

/** How a game stores the pad word. */
export interface PadEncoding {
  /** `low`: a pressed button is 0 (the hardware's way); `high`: it is 1. */
  polarity: 'low' | 'high';
  /** The two bytes swapped. */
  swap: boolean;
}

const swap16 = (v: number) => ((v & 0xff) << 8) | ((v >> 8) & 0xff);

export function sortCombo(buttons: Iterable<PadButton>): PadButton[] {
  const set = new Set(buttons);
  return PAD_ORDER.filter(b => set.has(b));
}

export function comboLabel(buttons: readonly PadButton[]): string {
  return buttons.length ? sortCombo(buttons).map(b => PAD_LABEL[b]).join(' + ') : 'nothing';
}

/** The 16-bit value the game's pad word holds while exactly `buttons` are pressed. */
export function padValue(buttons: readonly PadButton[], enc: PadEncoding): number {
  let bits = 0;
  for (const b of buttons) { bits |= PAD_BIT[b]; }
  const v = enc.polarity === 'low' ? ~bits & 0xffff : bits;
  return enc.swap ? swap16(v) : v;
}

/** The buttons a pad word value stands for. */
export function padButtons(value: number, enc: PadEncoding): PadButton[] {
  const v = enc.swap ? swap16(value & 0xffff) : value & 0xffff;
  const bits = enc.polarity === 'low' ? ~v & 0xffff : v;
  return PAD_ORDER.filter(b => (bits & PAD_BIT[b]) !== 0);
}

const hex = (v: number, digits: number) => (v >>> 0).toString(16).toUpperCase().padStart(digits, '0');

/** EE RAM addresses a code can name. */
const EE_MASK = 0x01ff_ffff;

/**
 * The activator around `body` (raw code lines): just the compare line with no body; a compare before each line for
 * one line or `each`; otherwise one multi-line compare (E) per 255 lines.
 */
export function jokerCode(address: number, value: number, body: readonly string[], each = false): string[] {
  const at = address & EE_MASK;
  const d = `D${hex(at, 7)} 0000${hex(value, 4)}`;
  if (!body.length) { return [d]; }
  if (each || body.length === 1) { return body.flatMap(line => [d, line]); }
  const out: string[] = [];
  for (let k = 0; k < body.length; k += 0xff) {
    const chunk = body.slice(k, k + 0xff);
    out.push(`E0${hex(chunk.length, 2)}${hex(value, 4)} 0${hex(at, 7)}`, ...chunk);
  }
  return out;
}

/** `AAAAAAAA VVVVVVVV` lines from text, comments and anything else dropped. */
export function codeLines(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const m = /^\s*([0-9a-f]{8})\s+([0-9a-f]{8})\s*$/i.exec(raw.replace(/\/\/.*$|#.*$|;.*$/, ''));
    if (m) { out.push(`${m[1].toUpperCase()} ${m[2].toUpperCase()}`); }
  }
  return out;
}

/** A place the game keeps its pad word, as a joker compares it. */
export interface PadCandidate {
  address: number;
  enc: PadEncoding;
  /** Where it was found: a live test, or the cheats already comparing it. */
  source: string;
}

/**
 * Where the game keeps the pad word, from memory before and while `combo` was held: halfwords that held "nothing
 * pressed" before and the combo after, in any encoding. A combo of two or more buttons rules out chance matches.
 */
export function padCandidates(changes: ReadonlyArray<{ address: number; before: Uint8Array; after: Uint8Array }>, combo: readonly PadButton[]): PadCandidate[] {
  const encodings: PadEncoding[] = [
    { polarity: 'low', swap: false }, { polarity: 'high', swap: false }, { polarity: 'low', swap: true }, { polarity: 'high', swap: true },
  ];
  const wanted = encodings.map(enc => ({ enc, idle: padValue([], enc), held: padValue(combo, enc) }));
  const out: PadCandidate[] = [];
  for (const c of changes) {
    const start = c.address % 2;
    for (let k = start; k + 1 < Math.min(c.before.length, c.after.length); k += 2) {
      const before = c.before[k] | (c.before[k + 1] << 8);
      const after = c.after[k] | (c.after[k + 1] << 8);
      const hit = wanted.find(w => w.idle === before && w.held === after);
      if (hit) { out.push({ address: (c.address + k) & EE_MASK, enc: hit.enc, source: 'found live' }); }
    }
  }
  return out;
}

/** Pad words the game's cheats already compare (16-bit equal compares whose values look like button combos). */
export function padCandidatesInCodes(codes: ReadonlyArray<{ code: number; value: number }>): PadCandidate[] {
  const seen = new Map<number, { low: number; high: number }>();
  const note = (address: number, value: number) => {
    const bits = popcount(value & 0xffff);
    const tally = seen.get(address) ?? { low: 0, high: 0 };
    if (bits >= 12 && bits < 16) { tally.low++; } else if (bits >= 1 && bits <= 4) { tally.high++; } else { return; }
    seen.set(address, tally);
  };
  for (const { code, value } of codes) {
    const op = code >>> 28;
    if (op === 0xd && value >>> 16 === 0) { note(code & EE_MASK, value); }
    if (op === 0xe && ((code >>> 24) & 0xf) === 0 && value >>> 28 === 0) { note(value & EE_MASK, code & 0xffff); }
  }
  return [...seen].sort((a, b) => (b[1].low + b[1].high) - (a[1].low + a[1].high))
    .map(([address, t]) => ({ address, enc: { polarity: t.low >= t.high ? 'low' : 'high', swap: false }, source: `${t.low + t.high} cheats compare it` }));
}

function popcount(v: number): number {
  let n = 0;
  for (let x = v; x; x &= x - 1) { n++; }
  return n;
}

export { hex as jokerHex };
