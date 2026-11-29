import { describe, expect, it } from 'vitest';
import reference from './fixtures/omniconvert-reference.json';
import { convertPs2Codes, detectPs2Format } from './engine';
import { translateError } from './translate';

/** MSVC's rand() after srand(1), which the reference conversions used for AR MAX code ids. */
function msvcRand(): () => number {
  let state = 1;
  return () => {
    state = (Math.imul(state, 214013) + 2531011) >>> 0;
    return (state >>> 16) & 0x7fff;
  };
}

/** The reference's "!<state>" lines as the port writes errors. */
const expectedText = (text: string) => text.split('\n').map(l => (l.startsWith('!') ? `// ${translateError(Number(l.slice(1)))}` : l)).join('\n');

/**
 * Where the port knowingly differs from omniconvert: the three slips fixed in translate.ts. Each entry names a case
 * ("from>to") and the cheat whose result differs.
 */
const KNOWN_DIFFERENCES: Record<string, string[]> = {
  // omniconvert computes `address & 0xFFFFFF + load offset` (the mask plus the offset); the port adds them.
  ...Object.fromEntries(['ps2.raw', 'ps2.ar-raw', 'ps2.ar1', 'ps2.ar2'].flatMap(from =>
    ['ps2.maxraw', 'ps2.armax'].map(to => [`${from}>${to}`, ['Pointer']]))),
  // omniconvert keeps AR hook codes for AR2 only (it tests DEV_AR2 twice); the port keeps them for AR1 as well.
  'ps2.raw>ps2.ar1': ['Enable (AR hook)'],
};

interface Case { from: string; to: string; input: string; expected: string }

describe('PS2 code conversion, against omniconvert', () => {
  const cases = (reference as { cases: Case[] }).cases;
  it.each(cases.map(c => [`${c.from} > ${c.to}`, c] as const))('%s', (_name, c) => {
    const actual = convertPs2Codes(c.input.trimEnd(), c.from, c.to, { random: msvcRand() });
    const expected = expectedText(c.expected);
    const known = KNOWN_DIFFERENCES[`${c.from}>${c.to}`] ?? [];
    const blocks = (t: string) => t.trimEnd().split('\n\n').filter(b => !known.some(name => b.startsWith(`${name}\n`) || b === name));
    expect(blocks(actual)).toEqual(blocks(expected));
  });
});

const lines = (...l: string[]) => l.join('\n');

describe('where the port corrects omniconvert', () => {
  it('adds the load offset of a pointer write to its address', () => {
    // 6: pointer write, size 0 (8-bit), address 0x345678, load offset 0x10.
    const out = convertPs2Codes(lines('Pointer', '60345678 00000010', '00010001 00000004'), 'ps2.raw', 'ps2.maxraw', { random: () => 0 });
    expect(out.split('\n')[2]).toBe('40345688 00010004');
  });

  it('keeps AR hook codes for Action Replay v1', () => {
    const hook = lines('Hook', '80100008 00100008', '0C041234 00000000');
    const viaAr1 = convertPs2Codes(convertPs2Codes(hook, 'ps2.raw', 'ps2.ar1'), 'ps2.ar1', 'ps2.raw');
    expect(viaAr1.split('\n').slice(1)).toEqual(['80100008 00100008', '0C041234 00000000']);
  });
});

describe('format detection', () => {
  // omniconvert's encryption of the corpus, as each format writes it.
  const encrypted = (to: string) => (reference as { cases: Case[] }).cases.find(c => c.from === 'ps2.raw' && c.to === to)!
    .expected.split('\n').filter(l => !l.startsWith('!')).join('\n');
  it.each(['ps2.raw', 'ps2.ar1', 'ps2.ar2', 'ps2.armax', 'ps2.cb', 'ps2.cb7-common', 'ps2.gs3', 'ps2.gs5'])('recognises %s', id => {
    expect(detectPs2Format(encrypted(id))).toBe(id);
  });
});
