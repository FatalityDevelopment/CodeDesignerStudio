import { describe, expect, it } from 'vitest';
import { findPattern, parseCheatBlocks, portCheats, portedText } from './cheatPorter';

const SIZE = 1 << 20;

/** Pseudo-random bytes, the same for a seed. */
function noise(length: number, seed: number): Uint8Array {
  const out = new Uint8Array(length);
  let x = seed >>> 0 || 1;
  for (let i = 0; i < length; i++) { x ^= x << 13; x ^= x >>> 17; x ^= x << 5; out[i] = x & 0xff; }
  return out;
}

/** A source dump and a target where everything from `from` on moved up by `shift`. */
function dumps(from: number, shift: number) {
  const source = noise(SIZE, 7);
  const target = new Uint8Array(SIZE);
  target.set(source.subarray(0, from));
  target.set(noise(shift, 99), from);
  target.set(source.subarray(from, SIZE - shift), from + shift);
  return { source, target };
}

describe('the cheat porter', () => {
  it('finds patterns as indexOf would', () => {
    const hay = Uint8Array.of(1, 2, 3, 0, 1, 2, 3, 1, 2);
    expect(findPattern(hay, Uint8Array.of(1, 2, 3))).toEqual([0, 4]);
    expect(findPattern(hay, Uint8Array.of(0, 1))).toEqual([3]);
    expect(findPattern(hay, Uint8Array.of(9))).toEqual([]);
  });

  it('reads code lists as named blocks', () => {
    const blocks = parseCheatBlocks('Infinite Health\n20100040 00000063\n$20100044 00000001\n\n// note\nMoney\n10100100 0000FFFF\n');
    expect(blocks.map(b => [b.name, b.lines.length])).toEqual([['Infinite Health', 2], ['Money', 1]]);
    expect(blocks[0].lines[0]).toEqual({ word1: 0x2010_0040, word2: 0x63 });
  });

  it('moves addresses to where their surroundings went, keeping values and code types', () => {
    const { source, target } = dumps(0x8_0000, 0x40);
    const blocks = parseCheatBlocks('Health\n20090040 00000063\n\nEarly\n10001000 0000FFFF\n');
    const { lines, log } = portCheats(source, target, blocks);
    expect(lines.map(l => [l.original, l.ported, l.confidence])).toEqual([
      ['20090040 00000063', '20090080 00000063', 100],
      ['10001000 0000FFFF', '10001000 0000FFFF', 100],
    ]);
    expect(lines[0].method).toMatch(/HexPattern/);
    expect(log[log.length - 1]).toBe('Complete: 2/2 codes ported.');
    expect(portedText(blocks, lines)).toBe('Health\n20090080 00000063\n\nEarly\n10001000 0000FFFF');
  });

  it('ports only the address words of multi-line codes', () => {
    const { source, target } = dumps(0x8_0000, 0x40);
    // A copy (both lines' first words are addresses) and a timer (nothing to port).
    const blocks = parseCheatBlocks('Copy\n50090040 00000010\n00090100 00000000\nTimer\nB0001000 00000000\n');
    const { lines } = portCheats(source, target, blocks);
    expect(lines.map(l => l.ported)).toEqual(['50090080 00000010', '00090140 00000000', 'B0001000 00000000']);
    expect(lines[2].method).toBe('Unchanged');
  });

  it('says when an address cannot be found', () => {
    const source = noise(SIZE, 3);
    const target = noise(SIZE, 4);
    const { lines } = portCheats(source, target, parseCheatBlocks('X\n20090040 00000001'));
    expect(lines[0].found).toBe(false);
    expect(lines[0].ported).toBeUndefined();
  });
});
