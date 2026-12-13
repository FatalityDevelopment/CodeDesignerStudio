import { describe, expect, it } from 'vitest';
import { branchDistance, commentTokens, groupedHex, operandTokens, selectedBranch, wordText } from './disasmText';

describe('disassembly text', () => {
  it('colour operands by register role', () => {
    const tokens = operandTokens('v0, 0x10(sp)').filter(t => t.text.trim());
    expect(tokens).toEqual([
      { text: 'v0', cls: 'dis-reg-v' }, { text: ',', cls: 'dis-punct' },
      { text: '0x10', cls: 'dis-num' }, { text: '(', cls: 'dis-punct' }, { text: 'sp', cls: 'dis-reg-sp' }, { text: ')', cls: 'dis-punct' },
    ]);
    expect(operandTokens('$f12, vf3')[0].cls).toBe('dis-reg');
    expect(operandTokens('a0, zero, -4').map(t => t.cls)).toContain('dis-reg-zero');
    expect(operandTokens('a0, zero, -4').at(-1)).toEqual({ text: '-4', cls: 'dis-num' });
  });

  it('measure branches in instructions', () => {
    expect(branchDistance(0x100, 0x11c, 4)).toBe('+7▼');
    expect(branchDistance(0x100, 0xf4, 4)).toBe('-3▲');
  });

  it('pick out values, addresses and outcomes in hints', () => {
    const isAddress = (v: number) => v >= 0x100000 && v < 0x2000000;
    const tokens = commentTokens('v0 ← [0x00301000] = 0x00000005 "Weapon" [TAKEN]', isAddress);
    const by = (cls: string) => tokens.filter(t => t.cls === cls).map(t => t.text);
    expect(by('dis-c-address')).toEqual(['0x00301000']);
    expect(by('dis-c-value')).toEqual(['0x00000005']);
    expect(by('dis-c-string')).toEqual(['"Weapon"']);
    expect(by('dis-c-taken')).toEqual(['[TAKEN]']);
    expect(by('dis-c-arrow')).toEqual(['←']);
    expect(tokens.map(t => t.text).join('')).toBe('v0 ← [0x00301000] = 0x00000005 "Weapon" [TAKEN]');
    expect(commentTokens('[sp + 0x0030]', isAddress).find(t => t.text === '0x0030')?.cls).toBe('dis-c-offset');
  });

  it('group wide values as Code Designer does', () => {
    expect(groupedHex('0034c7c0')).toBe('0034C7C0');
    expect(groupedHex('78614d6b636f6e4b0000000000000000')).toBe('78614D6B_636F6E4B_00000000_00000000');
  });
  it('mark a selected branch target and the rows it jumps over, but not for a jump', () => {
    const at = (flow: string, mnemonic: string, address: number, target: number) => ({ address, flow, mnemonic, target });
    expect(selectedBranch(at('INSTRUCTION_FLOW_BRANCH', 'bne', 0x100, 0xf0))).toEqual({ target: 0xf0, low: 0xf0, high: 0x100 });
    expect(selectedBranch(at('INSTRUCTION_FLOW_CALL', 'bal', 0x100, 0x120))).toEqual({ target: 0x120, low: 0x100, high: 0x120 });
    expect(selectedBranch(at('INSTRUCTION_FLOW_JUMP', 'j', 0x100, 0x200))).toBeNull();
    expect(selectedBranch(at('INSTRUCTION_FLOW_CALL', 'jal', 0x100, 0x200))).toBeNull();
    expect(selectedBranch(undefined)).toBeNull();
  });

  it('shows fixed-width instructions as words, variable-length ones as bytes', () => {
    const b64 = (bytes: number[]) => btoa(String.fromCharCode(...bytes));
    expect(wordText(b64([0x21, 0x10, 0x00, 0x00]), false, 'mips-r5900')).toBe('00001021');
    expect(wordText(b64([0x09, 0xd8]), false, 'x86')).toBe('09 D8');
    expect(wordText(b64([0x8b, 0x45, 0x08, 0x90]), false, 'x86')).toBe('8B 45 08 90');
    expect(wordText(b64([0x8d, 0x1c, 0x6b]), false, 'arm')).toBe('8D 1C 6B');
  });
});
