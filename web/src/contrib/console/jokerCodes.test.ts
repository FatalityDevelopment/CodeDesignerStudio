import { describe, expect, it } from 'vitest';
import { codeLines, comboLabel, jokerCode, padButtons, padCandidates, padCandidatesInCodes, padValue } from './jokerCodes';

const LOW = { polarity: 'low', swap: false } as const;

describe('joker codes', () => {
  it('encodes and decodes a combo in each encoding', () => {
    expect(padValue(['l1', 'r1'], LOW)).toBe(0xf3ff);
    expect(padValue(['l1', 'r1'], { polarity: 'high', swap: false })).toBe(0x0c00);
    expect(padValue(['l1', 'r1'], { polarity: 'low', swap: true })).toBe(0xfff3);
    expect(padButtons(0xbff7, LOW)).toEqual(['cross', 'start']);
    expect(comboLabel(['start', 'cross'])).toBe('X + Start');
    expect(comboLabel([])).toBe('nothing');
  });

  it('wraps codes in compare lines', () => {
    expect(jokerCode(0x003f_a2b0, 0xf3ff, [])).toEqual(['D03FA2B0 0000F3FF']);
    expect(jokerCode(0x203f_a2b0, 0xf3ff, ['20123456 000003E8'])).toEqual(['D03FA2B0 0000F3FF', '20123456 000003E8']);
    expect(jokerCode(0x3fa2b0, 0xf3ff, ['A', 'B'])).toEqual(['E002F3FF 003FA2B0', 'A', 'B']);
    expect(jokerCode(0x3fa2b0, 0xf3ff, ['A', 'B'], true)).toEqual(['D03FA2B0 0000F3FF', 'A', 'D03FA2B0 0000F3FF', 'B']);
    expect(jokerCode(0x10, 1, Array.from({ length: 256 }, () => 'X')).filter(l => l.startsWith('E'))).toEqual(['E0FF0001 00000010', 'E0010001 00000010']);
    expect(codeLines('// note\n20123456 000003e8 // health\nnot a code\n')).toEqual(['20123456 000003E8']);
  });

  it('finds the pad word in memory before and while a combo is held', () => {
    const word = (v: number) => [v & 0xff, v >> 8];
    const changes = [
      { address: 0x3fa2ae, before: new Uint8Array([1, 2, ...word(0xffff), 9]), after: new Uint8Array([3, 4, ...word(0xf3ff), 9]) },
      { address: 0x500000, before: new Uint8Array(word(0)), after: new Uint8Array(word(0x0c00)) },
      { address: 0x600000, before: new Uint8Array(word(0xffff)), after: new Uint8Array(word(0xfbff)) },
    ];
    expect(padCandidates(changes, ['l1', 'r1'])).toEqual([
      { address: 0x3fa2b0, enc: LOW, source: 'found live' },
      { address: 0x500000, enc: { polarity: 'high', swap: false }, source: 'found live' },
    ]);
  });

  it('finds pad words the game\'s cheats compare', () => {
    const found = padCandidatesInCodes([
      { code: 0xd03f_a2b0, value: 0xfffe }, { code: 0x2012_3456, value: 1 },
      { code: 0xe002_f3ff, value: 0x003f_a2b0 }, { code: 0xd012_0000, value: 0x0003 },
    ]);
    expect(found[0]).toEqual({ address: 0x3fa2b0, enc: LOW, source: '2 cheats compare it' });
    expect(found).toHaveLength(2);
  });
});
