import { describe, expect, it } from 'vitest';
import { dumpId, instructionOf } from './memoryDump';
import { fromBase64 } from './cdp';

describe('memory dumps', () => {
  it('give a stable id per path, whatever its case', () => {
    expect(dumpId('F:\Dumps\EE.bin')).toBe(dumpId('f:\dumps\ee.BIN'));
    expect(dumpId('a.bin')).not.toBe(dumpId('b.bin'));
    expect(dumpId('a.bin')).toMatch(/^dump-[0-9a-f]{8}$/);
  });

  it('classify the disassembler\'s lines as the debug server does', () => {
    const call = instructionOf(0x100000, 0x0c040000, 'jal     0x00100000', false);
    expect(call).toMatchObject({ mnemonic: 'jal', operands: '0x00100000', flow: 'INSTRUCTION_FLOW_CALL', target: 0x100000, in_delay_slot: false });
    expect(Array.from(fromBase64(call.bytes))).toEqual([0x00, 0x00, 0x04, 0x0c]);
    expect(instructionOf(0, 0, 'beq     t8, zero, 0x0010000c', false)).toMatchObject({ flow: 'INSTRUCTION_FLOW_BRANCH', target: 0x10000c });
    expect(instructionOf(0, 0, 'jr      ra', false).flow).toBe('INSTRUCTION_FLOW_RETURN');
    expect(instructionOf(0, 0, 'jr      t9', false)).toMatchObject({ flow: 'INSTRUCTION_FLOW_JUMP', target: null });
    expect(instructionOf(0, 0, 'break', false).flow).toBe('INSTRUCTION_FLOW_NORMAL');
    expect(instructionOf(0, 0, '.word   0x41a13b7e', false).flow).toBe('INSTRUCTION_FLOW_INVALID');
    expect(instructionOf(0, 0, 'nop', true)).toMatchObject({ mnemonic: 'nop', operands: '', in_delay_slot: true });
  });
});
