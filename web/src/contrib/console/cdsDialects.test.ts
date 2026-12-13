import { describe, expect, it } from 'vitest';
import {
  CDS_DIALECTS, CDS_NDS_LANGUAGE, CDS_XBOX_LANGUAGE, hasCds, looksLikeScript, NDS_MNEMONIC, scriptConsole,
} from './cdsDialects';
import { applyPlan, assertHolds, CDS_LANGUAGE, resultText, type CdsResult } from './cdsLanguage';

describe('CDS dialects', () => {
  it('picks a script\'s console from lines only one dialect has, else the fallback, else the PS2', () => {
    expect(scriptConsole('address $02100000\nthumb\nmovs r0, #1')).toBe('nds');
    expect(scriptConsole('cpu arm7 // sub CPU\naddress $02380000', 'ps2')).toBe('nds');
    expect(scriptConsole('address $00100000\nli $v0, 5', 'nds')).toBe('ps2');
    expect(scriptConsole('address $02100000\nmov r0, #1', 'nds')).toBe('nds');
    expect(scriptConsole('address $02100000\nmov r0, #1', 'n64')).toBe('ps2');
    expect(scriptConsole('address $02100000\nmov r0, #1')).toBe('ps2');
    // `$a0` is hex in the DS dialect: not a PS2 register by itself.
    expect(scriptConsole('hexcode $a0', 'nds')).toBe('nds');
    expect(scriptConsole('address $00012345\nmov dword ptr [esi + 0x10], 0x63')).toBe('xbox');
    expect(scriptConsole('address $00100000\npush ebp', 'ps2')).toBe('xbox');
    expect(scriptConsole('address $00100000\nnop', 'xbox')).toBe('xbox');
  });

  it('knows which consoles have a dialect and its language', () => {
    expect(hasCds('ps2') && hasCds('nds')).toBe(true);
    expect(hasCds('n64') || hasCds(undefined)).toBe(false);
    expect(CDS_DIALECTS.ps2.language).toBe(CDS_LANGUAGE);
    expect(CDS_DIALECTS.nds).toMatchObject({ language: CDS_NDS_LANGUAGE, format: 'nds-ar', cpu: 'arm9' });
    expect(hasCds('xbox')).toBe(true);
    expect(CDS_DIALECTS.xbox).toMatchObject({ language: CDS_XBOX_LANGUAGE, format: 'xbox-raw', cpu: 'x86' });
  });

  it('tells a script from plain codes', () => {
    expect(looksLikeScript('02200000 000003E7\n52200020 00000001 // test\nD2000000 00000000')).toBe(false);
    expect(looksLikeScript('E2000000 00000010\n12345678 9ABCDEF0')).toBe(false);
    expect(looksLikeScript('0220000 3E7')).toBe(false);
    expect(looksLikeScript('freeze $02200000 = 3E7')).toBe(true);
    expect(looksLikeScript('02200000 000003E7\naddress $02100000\nnop')).toBe(true);
  });

  it('matches ARM and Thumb mnemonics with conditions and suffixes', () => {
    for (const m of ['add', 'addeqs', 'addseq', 'ldrneb', 'ldrsh', 'stmfd', 'ldmia', 'bl', 'blx', 'bxle', 'smlabt', 'push', 'MOVS']) {
      expect(NDS_MNEMONIC.test(m), m).toBe(true);
    }
    for (const w of ['address', 'r0', 'blah', 'freeze', 'addx']) { expect(NDS_MNEMONIC.test(w), w).toBe(false); }
  });
});

describe('the DS compiler\'s result', () => {
  /** What `nds cds compile - --json` printed. */
  const RESULT: CdsResult = {
    errors: false,
    cpu: 'arm7',
    diagnostics: [],
    codes: [{ code: '12380000', value: '00002001', line: 4 }],
    words: [{ address: '02380000', word: '00002001', size: 2 }],
    sidecars: [{ kind: 'assert', address: '02380000', equal: false, op: '<', value: '00000005', line: 5 }],
  };

  it('plans asserts with their comparison', () => {
    expect(applyPlan(RESULT).asserts).toEqual([{ address: 0x2380000, op: '<', value: 5, line: 5 }]);
    expect(resultText('mod.cds', RESULT)).toContain('assert mem[02380000] < 00000005');
  });

  it('checks asserts unsigned', () => {
    expect(assertHolds('==', 5, 5) && assertHolds('!=', 5, 6)).toBe(true);
    expect(assertHolds('<', 4, 5) && !assertHolds('<', 5, 5)).toBe(true);
    expect(assertHolds('>', 0xFFFFFFFF, 1)).toBe(true);
    expect(assertHolds('<', -1, 1)).toBe(false);
  });
});
