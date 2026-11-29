import { describe, expect, it } from 'vitest';
import type { Region, TargetDescription } from './cdp';
import { decodeAccess, parseTraceRange } from './accessTrace';
import { createLabelSet } from './labels';

const cdvd: Region = {
  id: 'cdvd', name: 'CDVD', start: 0x1f402000, length: 0x20, kind: 'REGION_KIND_IO', description: '', view: '', children: [],
  io_registers: [{ name: 'CDVD_S_COMMAND', address: 0x1f402016, bits: 8, access: 'IO_ACCESS_READ_WRITE', description: '', fields: [] }],
};
const d = {
  system: { id: 'ps2', name: 'PS2', manufacturer: '', variant: '' },
  cpus: [{ id: 'iop', code_space: 'iop-ram' }],
  spaces: [
    { id: 'iop', kind: 'SPACE_KIND_CPU_BUS', size: 2 ** 32, regions: [cdvd] },
    { id: 'iop-ram', kind: 'SPACE_KIND_MEMORY', size: 0x200000, regions: [] },
  ],
} as unknown as TargetDescription;

describe('access traces', () => {
  it('read ranges typed as space, hex address and length', () => {
    expect(parseTraceRange('iop 1f402016 3')).toMatchObject({ space: 'iop', address: 0x1f402016, length: 3 });
    expect(parseTraceRange('ee 0x1000a000 0x100')).toMatchObject({ space: 'ee', address: 0x1000a000, length: 0x100 });
    expect(parseTraceRange('iop 1f402016')).toMatchObject({ length: 4 });
    expect(parseTraceRange('gs-vram 0 4')).toMatch(/traced in/);
    expect(parseTraceRange('iop zz 4')).toMatch(/not a hex address/);
    expect(parseTraceRange('iop 10 -1')).toMatch(/not a length/);
  });

  it('name the register and the function of each access', () => {
    const labels = createLabelSet('t', 'modules', 'test');
    labels.update([{ space: 'iop-ram', address: 0x2d000, name: 'sceCdApplySCmd' }]);
    const a = decodeAccess(d, {
      index: 3, frame: 0, cpu: 'iop', pc: 0x8002d040,
      access: { address: { space: 'iop', address: 0x1f402016 }, length: 1, write: true, value: { bytes: btoa('\x03') } },
    });
    expect(a).toMatchObject({ cpu: 'iop', where: 'sceCdApplySCmd+0x40', register: 'CDVD_S_COMMAND', write: true, value: '03' });
    const inside = decodeAccess(d, { index: 4, frame: 0, cpu: 'iop', pc: 0, access: { address: { space: 'iop', address: 0x1f402017 }, length: 1, write: false } });
    expect(inside?.register).toBeUndefined();
    labels.dispose();
  });
});
