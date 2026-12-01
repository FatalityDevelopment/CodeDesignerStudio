import { describe, expect, it } from 'vitest';
import type { Cpu, MemorySpace, Region } from './cdp';
import { codeViewOf } from './regionCode';

const region = (id: string, start: number, length: number, of?: string): Region => ({
  id, name: id, start, length, kind: of ? 'REGION_KIND_MIRROR' : 'REGION_KIND_RAM', description: '', view: '', children: [], io_registers: [],
  mirror_of: of ? { space: of, address: 0 } : null,
});
const space = (id: string, cpus: string[], regions: Region[] = []): MemorySpace => ({
  id, name: id, kind: regions.length ? 'SPACE_KIND_CPU_BUS' : 'SPACE_KIND_MEMORY', size: 0x200_0000, base: 0, writable: true, big_endian: false, cpus, regions, watchable: false,
});
const cpu = (id: string, codeSpace: string): Cpu => ({
  id, name: id, isa: 'mips', alternate_isas: [], big_endian: false, address_bits: 32, code_space: codeSpace, register_groups: [], independently_steppable: true, capabilities: [],
});

// As Ps2Emulator describes the PS2.
const spaces = [
  space('ee', ['ee'], [region('kuseg-ram', 0, 0x200_0000, 'ee-ram'), region('uncached-ram', 0x2000_0000, 0x200_0000, 'ee-ram'), region('scratchpad', 0x7000_0000, 0x4000, 'scratchpad'), region('bios', 0xbfc0_0000, 0x40_0000, 'bios')]),
  space('ee-ram', ['ee']), space('scratchpad', ['ee']), space('bios', ['ee']), space('vu1-code', ['ee']), space('gs-vram', []),
  space('iop-ram', ['iop']), space('iop', ['iop'], [region('ram', 0, 0x20_0000, 'iop-ram')]),
];
const cpus = [cpu('ee', 'ee'), cpu('iop', 'iop-ram')];
const view = (id: string, pcs?: Record<string, number>) => codeViewOf(spaces.find(s => s.id === id)!, cpus, spaces, pcs);

describe('memory regions as code', () => {
  it('open where their CPU sees them', () => {
    expect(view('ee-ram')).toEqual({ cpu: 'ee', address: 0 });
    expect(view('scratchpad')).toEqual({ cpu: 'ee', address: 0x7000_0000 });
    expect(view('bios')).toEqual({ cpu: 'ee', address: 0xbfc0_0000 });
    expect(view('iop-ram')).toEqual({ cpu: 'iop', address: 0 });
    expect(view('ee')).toEqual({ cpu: 'ee', address: 0 });
  });

  it('open at the PC when it is inside them', () => {
    expect(view('ee-ram', { ee: 0x0010_2000 })).toEqual({ cpu: 'ee', address: 0x0010_2000 });
    expect(view('bios', { ee: 0x0010_2000 })).toEqual({ cpu: 'ee', address: 0xbfc0_0000 });
    expect(view('ee', { ee: 0x0010_2000 })).toEqual({ cpu: 'ee', address: 0x0010_2000 });
  });

  it('are not code where no CPU runs from them', () => {
    expect(view('vu1-code')).toBeUndefined();
    expect(view('gs-vram')).toBeUndefined();
  });
});

describe('bus addresses', () => {
  it('map to the memory they show', async () => {
    const { physicalOf } = await import('./regionCode');
    expect(physicalOf('ee', 0x0010_0000, spaces)).toEqual({ space: 'ee-ram', address: 0x10_0000 });
    expect(physicalOf('ee', 0x2010_0000, spaces)).toEqual({ space: 'ee-ram', address: 0x10_0000 });
    expect(physicalOf('ee', 0x7000_0010, spaces)).toEqual({ space: 'scratchpad', address: 0x10 });
    expect(physicalOf('ee', 0x1000_0000, spaces)).toBeUndefined();
    expect(physicalOf('ee-ram', 0x10, spaces)).toBeUndefined();
  });
});
