import { describe, expect, it } from 'vitest';
import { describeFile, detectFormat, headerFields, parseArchive, serializeArchive } from './cheatArchiveModel';

const CMP = `^1 = Hash: F0DA487A
^2 = GameID: SLUS_216.93
^3 = NAME: 7 Wonders Ancient World
!Masters:
+Enable Code (MUST BE ON)
$901C3498 0C070CCE
!!
!Jokers:
+Player 1 Controller
$0023EC82 0000[Joker:PS2]
!!
!Misc Codes:
+Gain 1000 Points Per Break
%Credit: Skiller
$2010DE30 34842710
+Always Give Stones
%Credit: Skiller
$2011A1B4 AC440000
$2011A138 AC460000
!!
`;

const CD = `[--SectionStart:Others--]

[Infinite Ammo]
// Description: Never reload
// Author: Tyler
2034A5B0 24020063

[Moon Jump]
D03A5CC2 0000BFFF
2034A5B4 3C024000
`;

describe('cheat archive files', () => {
  it('read CMP files: header, folders, credits and codes', () => {
    const doc = parseArchive(CMP);
    expect(doc.format).toBe('cmp');
    expect(headerFields(doc)).toMatchObject({ gameid: 'SLUS_216.93', name: '7 Wonders Ancient World' });
    expect(doc.folders.map(f => [f.name, f.cheats.length])).toEqual([['Masters', 1], ['Jokers', 1], ['Misc Codes', 2]]);
    expect(doc.folders[2].cheats[1]).toEqual({ name: 'Always Give Stones', credits: ['Skiller'], notes: [], codes: ['2011A1B4 AC440000', '2011A138 AC460000'] });
    expect(doc.folders[1].cheats[0].codes).toEqual(['0023EC82 0000[Joker:PS2]']);
  });

  it('write CMP files back as they were', () => {
    expect(serializeArchive(parseArchive(CMP))).toBe(CMP);
  });

  it('read and write Code Designer cheat files', () => {
    const doc = parseArchive(CD);
    expect(doc.format).toBe('cd');
    expect(doc.folders[0].name).toBe('Others');
    expect(doc.folders[0].cheats[0]).toEqual({ name: 'Infinite Ammo', credits: ['Tyler'], notes: ['Never reload'], codes: ['2034A5B0 24020063'] });
    expect(serializeArchive(doc)).toBe(CD);
  });

  it('read plain text as name lines and their codes', () => {
    const doc = parseArchive('Max Money\n2034A5B0 05F5E0FF\n\nAll Weapons\n2034A5C0 FFFFFFFF\n2034A5C4 FFFFFFFF\n');
    expect(detectFormat('Max Money\n2034A5B0 05F5E0FF')).toBe('plain');
    expect(doc.folders[0].cheats.map(c => [c.name, c.codes.length])).toEqual([['Max Money', 1], ['All Weapons', 2]]);
  });

  it('name files by title and serial', () => {
    expect(describeFile('007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt')).toEqual({ title: '007 Agent Under Fire (NTSC-U)', serial: 'SLUS_202.65' });
    expect(describeFile('007_ Nightfire.CMP.txt')).toEqual({ title: '007  Nightfire' });
  });
});
