import { describe, expect, it } from 'vitest';
import type { Cpu } from './cdp';
import { machineCpus } from './consoleService';

const cpu = (id: string, name: string): Cpu => ({
  id, name, isa: 'mips-r5900', alternate_isas: [], big_endian: false, address_bits: 32, code_space: id,
  register_groups: [], independently_steppable: false, capabilities: [],
});

describe('the CPUs listed', () => {
  const ee = cpu('ee', 'Emotion Engine (R5900)');
  const iop = cpu('iop', 'I/O Processor (R3000A)');
  const dumps = [cpu('dump-0001', 'ee-ram.bin (dump)'), cpu('dump-0002', 'gs-vram.bin (dump)')];

  it('are the machine\'s own, without the memory dumps open', () => {
    expect(machineCpus([ee, iop, ...dumps], dumps)).toEqual([ee, iop]);
  });

  it('are none when only dumps are open', () => {
    expect(machineCpus(dumps, dumps)).toEqual([]);
  });

  it('are all of them with no dumps open', () => {
    expect(machineCpus([ee, iop], [])).toEqual([ee, iop]);
  });
});
