import { describe, expect, it } from 'vitest';
import { normalizeSerial, serialIn } from './gameInfo';

describe('game serials', () => {
  it('are written as cover sources and game lists write them', () => {
    for (const s of ['SLUS_216.93', 'slus-21693', 'SLUS21693', ' SLUS_21693 ']) { expect(normalizeSerial(s)).toBe('SLUS-21693'); }
    expect(normalizeSerial('CUSA07691')).toBe('CUSA-07691');
    expect(normalizeSerial('not a serial')).toBe('NOT A SERIAL');
  });

  it('are found in file names', () => {
    expect(serialIn('007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt')).toBe('SLUS-20265');
    expect(serialIn('SOCOM II SCUS-97275.txt')).toBe('SCUS-97275');
    expect(serialIn('007_ Nightfire.CMP.txt')).toBeUndefined();
  });
});
