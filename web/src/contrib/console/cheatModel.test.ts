import { describe, expect, it } from 'vitest';
import { codesBinary, onceWrites, parseCheatList, parsePasted, serializeCheatList, type CheatList } from './cheatModel';

describe('the cheat manager model', () => {
  it('reads and writes a list file', () => {
    const list: CheatList = {
      title: 'Mine', game: 'SCUS-97275', cheats: [
        { name: 'Health', section: 'Player', enabled: true, source: '20123456 000003E8', notes: 'full' },
        { name: 'Moon jump', enabled: false, source: 'freeze half $00347A52 = 03E7' },
      ],
    };
    const text = serializeCheatList(list);
    expect(text).toContain('"section": "Player"');
    expect(text).not.toContain('"notes": ""');
    expect(parseCheatList(text, 'x')).toEqual(list);
    expect(parseCheatList('{"cheats":[{"source":"nop"}]}', 'Untitled')).toEqual({ title: 'Untitled', game: undefined, cheats: [{ name: '', enabled: true, source: 'nop' }] });
  });

  it('splits pasted codes into cheats by their name lines', () => {
    const cheats = parsePasted('20000000 00000001\n#Infinite Health\n20123456 000003e8\n\n[Max Ammo]\n20789ABC  000001F4\nWalk through walls\n10200000 00001234\nNo codes here\n');
    expect(cheats).toEqual([
      { name: 'Pasted', enabled: true, source: '20000000 00000001' },
      { name: 'Infinite Health', enabled: true, source: '20123456 000003E8' },
      { name: 'Max Ammo', enabled: true, source: '20789ABC 000001F4' },
      { name: 'Walk through walls', enabled: true, source: '10200000 00001234' },
    ]);
  });

  it('sends write codes once and counts the ones only the engine applies', () => {
    const { writes, engineOnly } = onceWrites([
      { code: 0x2010_0000, value: 0x2402_0005 }, { code: 0x2010_0004, value: 0 },
      { code: 0x1020_0000, value: 0x1234 }, { code: 0x0030_0000, value: 0x7f },
      { code: 0xe001_0001, value: 0x0030_0000 },
    ]);
    expect(writes.map(w => [w.address, [...w.bytes]])).toEqual([
      [0x10_0000, [5, 0, 2, 0x24, 0, 0, 0, 0]], [0x20_0000, [0x34, 0x12]], [0x30_0000, [0x7f]],
    ]);
    expect(engineOnly).toBe(1);
  });

  it('saves codes as raw little-endian pairs', () => {
    expect([...codesBinary([{ code: 0x2012_3456, value: 0x3e8 }])]).toEqual([0x56, 0x34, 0x12, 0x20, 0xe8, 3, 0, 0]);
  });
});
