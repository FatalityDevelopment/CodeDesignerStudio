import { describe, expect, it } from 'vitest';
import { applyPlan, labelsIn, markersFor, resultText, type CdsResult } from './cdsLanguage';

/** What `ps2 cds compile - --json` printed for a small script. */
const RESULT: CdsResult = {
  errors: false,
  diagnostics: [{ severity: 'warning', code: 'CDS0003', line: 3, column: 1, message: 'register $t9 is clobbered by mem[] expansion' }],
  codes: [{ code: '20100000', value: '24020005', line: 2 }, { code: '20100010', value: '00000007', line: 4 }],
  words: [{ address: '00100000', word: '24020005' }],
  sidecars: [
    { kind: 'assert', address: '00100000', equal: true, value: '00000000', line: 1 },
    { kind: 'breakpoint', address: '00100004', line: 5 },
    { kind: 'watchpoint', address: '00300000', size: 2, access: 'readwrite', line: 6 },
    { kind: 'log', message: 'done', line: 7 },
  ],
};

describe('CDS in the editor', () => {
  it('places markers on the token a diagnostic names, or the whole line', () => {
    const lines = ['address $00100000', '  li q9, 1'];
    const markers = markersFor([
      { severity: 'error', code: 'CDS0013', line: 2, column: 6, message: "unrecognized GPR register 'q9'" },
      { severity: 'warning', code: null, line: 1, column: 1, message: 'whole line' },
    ], l => lines[l - 1]);
    expect(markers[0]).toMatchObject({ startLineNumber: 2, startColumn: 6, endColumn: 8, severity: 'error', code: 'CDS0013' });
    expect(markers[1]).toMatchObject({ startColumn: 1, endColumn: lines[0].length + 1, code: undefined });
  });

  it('finds the labels a script defines', () => {
    expect(labelsIn('main:\n  :loop:\nnop // x:\nend: // done\nscope s {\n')).toEqual(['main', 'loop', 'end']);
  });

  it('plans an apply: asserts, one cheat of every code, points and messages', () => {
    const plan = applyPlan(RESULT);
    expect(plan.asserts).toEqual([{ address: 0x100000, equal: true, value: 0, line: 1 }]);
    expect(plan.cheat).toBe('20100000 24020005\n20100010 00000007');
    expect(plan.breakpoints).toEqual([{ address: 0x100004, line: 5 }]);
    expect(plan.watchpoints).toEqual([{ address: 0x300000, size: 2, kind: 'ACCESS', line: 6 }]);
    expect(plan.logs).toEqual(['done']);
  });

  it('writes the compile as output text', () => {
    const text = resultText('mod.cds', RESULT);
    expect(text.split('\n')[0]).toBe('mod.cds: 2 codes, 1 words; 0 errors, 1 warnings');
    expect(text).toContain('  3:1 warning CDS0003: register $t9 is clobbered by mem[] expansion');
    expect(text).toContain('  line 6: watchpoint readwrite 00300000, 2 bytes');
    expect(text.endsWith('20100010 00000007')).toBe(true);
  });
});
