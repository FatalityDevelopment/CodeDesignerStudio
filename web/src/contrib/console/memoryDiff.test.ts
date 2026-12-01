import { describe, expect, it } from 'vitest';
import { changedBytes, diffBuffers, fromWire, hunkWords, toHunks, wordValue } from './memoryDiff';

describe('Memory Diff', () => {
  it('finds changed words in two buffers, joining neighbours', () => {
    const a = new Uint8Array(64);
    const b = a.slice();
    b[5] = 1; b[9] = 2; b[40] = 3;
    const { changes, truncated } = diffBuffers(a, b, 'ee-ram', 0x1000);
    expect(truncated).toBe(false);
    expect(changes.map(c => [c.address, c.after.length])).toEqual([[0x1004, 8], [0x1028, 4]]);
    expect(Array.from(changes[0].after)).toEqual([0, 1, 0, 0, 0, 2, 0, 0]);
  });

  it('stops at the limit and says so', () => {
    const a = new Uint8Array(64);
    const b = a.map((_, i) => (i % 8 === 0 ? 1 : 0));
    const { changes, truncated } = diffBuffers(a, b, 'ee-ram', 0, 4, 3);
    expect(changes.length).toBe(3);
    expect(truncated).toBe(true);
  });

  it('groups close changes into hunks and counts changed bytes', () => {
    const c = (address: number, before: number[], after: number[]) => ({ space: 'ee-ram', address, before: new Uint8Array(before), after: new Uint8Array(after) });
    const hunks = toHunks([c(0x200, [0, 0, 0, 0], [1, 0, 0, 0]), c(0x100, [1, 2, 3, 4], [1, 2, 9, 9]), c(0x120, [0, 0, 0, 0], [0, 0, 0, 7])]);
    expect(hunks.map(h => [h.start, h.end, h.bytes])).toEqual([[0x100, 0x124, 3], [0x200, 0x204, 1]]);
    expect(changedBytes(hunks)).toBe(4);
  });

  it('splits a hunk into aligned words with each side\'s value', () => {
    const [h] = toHunks([{ space: 'ee-ram', address: 0x102, before: new Uint8Array([1, 2, 3, 4]), after: new Uint8Array([1, 9, 3, 8]) }]);
    const words = hunkWords(h);
    expect(words.map(w => w.address)).toEqual([0x100, 0x104]);
    expect(words[0].before).toEqual([undefined, undefined, 1, 2]);
    expect(words[0].changed).toEqual([false, false, false, true]);
    expect(wordValue(words[0].after)).toBeUndefined();
    expect(wordValue([0x78, 0x56, 0x34, 0x12])).toBe(0x12345678);
  });

  it('reads the emulator\'s changes', () => {
    const c = fromWire({ range: { space: 'ee-ram', address: '4096', length: 4 }, before: 'AAAAAA==', after: 'AQIDBA==' });
    expect(c.address).toBe(4096);
    expect(Array.from(c.after)).toEqual([1, 2, 3, 4]);
  });
});
