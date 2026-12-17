import { describe, expect, it } from 'vitest';
import type { IoRegister, Region, TargetDescription } from './cdp';
import {
  coverage, coverageText, decodeFields, fieldText, registerAt, valueOf, withHardwareMaps, type HardwareMap,
} from './hardwareMap';
import ps2MapText from '../../../../packs/ps2/knowledge/hardware.json?raw';
import ndsMapText from '../../../../packs/nds/knowledge/hardware.json?raw';

const chcr: IoRegister = {
  name: 'D2_CHCR', address: 0x1000a000, bits: 32, access: 'IO_ACCESS_READ_WRITE', description: 'GIF channel control',
  fields: [
    { name: 'STR', lsb: 8, width: 1, description: 'Start', values: {} },
    { name: 'DIR', lsb: 0, width: 1, description: 'Direction', values: { 0: 'to memory', 1: 'from memory' } },
    { name: 'MOD', lsb: 2, width: 2, description: 'Mode', values: { 0: 'normal', 1: 'chain', 2: 'interleave' } },
  ],
};
const csr: IoRegister = { name: 'GS_CSR', address: 0x12001000, bits: 64, access: 'IO_ACCESS_READ_WRITE', description: '', fields: [] };

const region = (id: string, start: number, length: number, io: IoRegister[], children: Region[] = []): Region =>
  ({ id, name: id, start, length, kind: 'REGION_KIND_IO', description: '', view: '', children, io_registers: io });

const regions = [
  region('ee-io', 0x10000000, 0x10000, [], [region('dma-gif', 0x1000a000, 0x1000, [chcr])]),
  region('gs-priv', 0x12000000, 0x2000, [], [region('gs-control', 0x12001000, 0x1000, [csr])]),
];

describe('device registers from Describe', () => {
  it('find the register covering an address, in the innermost region', () => {
    expect(registerAt(regions, 0x1000a002)?.register.name).toBe('D2_CHCR');
    expect(registerAt(regions, 0x1000a002)?.region.id).toBe('dma-gif');
    expect(registerAt(regions, 0x12001007)?.register.name).toBe('GS_CSR');
    expect(registerAt(regions, 0x1000a004)).toBeUndefined();
    expect(registerAt(regions, 0x20000000)).toBeUndefined();
  });

  it('decode fields lowest first, naming values', () => {
    const value = valueOf(new Uint8Array([0x05, 0x01, 0, 0]));
    expect(value).toBe(0x105n);
    const fields = decodeFields(chcr, value);
    expect(fields.map(f => f.field.name)).toEqual(['DIR', 'MOD', 'STR']);
    expect(fields.map(fieldText)).toEqual(['1 (from memory)', '0x1 (chain)', '1']);
  });

  it('decode fields above bit 32', () => {
    const display: IoRegister = { ...csr, fields: [{ name: 'DW', lsb: 32, width: 12, description: '', values: {} }] };
    const value = valueOf(new Uint8Array([0, 0, 0, 0, 0x7f, 0x0a, 0, 0]));
    expect(decodeFields(display, value)[0].value).toBe(0xa7fn);
  });

  it('count registers and those with fields', () => {
    expect(coverage(regions[0])).toEqual({ registers: 1, withFields: 1 });
    expect(coverageText(coverage(regions[1]))).toBe('1 register, 0 with fields');
    expect(coverageText(coverage(region('ram', 0, 16, [])))).toBe('');
  });
});

describe('register maps from packs', () => {
  const target = (regions: Region[]): TargetDescription => ({
    system: { id: 'ps2', name: 'PlayStation 2', manufacturer: '', variant: '' }, cpus: [],
    spaces: [{ id: 'ee', name: 'EE', kind: 'SPACE_KIND_CPU_BUS', size: 2 ** 32, base: 0, writable: true, big_endian: false, cpus: [], regions, watchable: false }],
    screens: [], input_ports: [], storage: [], expansions: [], cheat_formats: [], capabilities: [], settings_schema_json: '', extensions: [], revision: 1,
  });
  const map = (blocks: Region[]): HardwareMap => ({ format: 1, system: 'ps2', source: 'PS2 pack', spaces: { ee: blocks } });
  const gif = region('dma-gif', 0x1000a000, 0x1000, [chcr]);

  it('add blocks inside the region holding them', () => {
    const d = withHardwareMaps(target([region('ee-io', 0x10000000, 0x10000, [])]), [map([gif])]);
    const io = d.spaces[0].regions[0];
    expect(io.children.map(c => c.id)).toEqual(['dma-gif']);
    expect(io.children[0].description).toBe(' (from the PS2 pack)');
    expect(registerAt(d.spaces[0].regions, 0x1000a000)?.register.name).toBe('D2_CHCR');
  });

  it('keep what the emulator describes', () => {
    const own = target(regions);
    const d = withHardwareMaps(own, [map([region('other-gif', 0x1000a000, 0x1000, [{ ...chcr, name: 'MINE' }])])]);
    expect(registerAt(d.spaces[0].regions, 0x1000a000)?.register.name).toBe('D2_CHCR');
  });

  it('fill a region of the same range, and place blocks nothing holds in order', () => {
    const d = withHardwareMaps(target([region('gif', 0x1000a000, 0x1000, []), region('ram', 0, 0x100, [])]), [map([gif, region('gs', 0x12000000, 0x2000, [csr])])]);
    expect(d.spaces[0].regions.map(r => r.id)).toEqual(['ram', 'gif', 'gs']);
    expect(d.spaces[0].regions.find(r => r.id === 'gif')?.io_registers).toEqual([chcr]);
  });

  it('leave other consoles alone', () => {
    const d = target([]);
    expect(withHardwareMaps({ ...d, system: { ...d.system, id: 'n64' } }, [map([gif])]).spaces[0].regions).toEqual([]);
  });

  it('read the PS2 pack map', () => {
    const ps2 = JSON.parse(ps2MapText) as HardwareMap;
    expect(ps2.format).toBe(1);
    const d = withHardwareMaps(target([region('ee-io', 0x10000000, 0x10000, [])]), [ps2]);
    const hit = registerAt(d.spaces[0].regions, 0x1000a000);
    expect(hit?.register.name).toBe('D2_CHCR');
    expect(decodeFields(hit!.register, 0x100n).find(f => f.field.name === 'STR')?.value).toBe(1n);
    expect(ps2.spaces.iop.flatMap(b => b.io_registers).find(r => r.name === 'I_STAT')?.address).toBe(0x1f801070);
  });

  it('read the DS pack map, for both CPUs', () => {
    const nds = JSON.parse(ndsMapText) as HardwareMap;
    expect(nds.format).toBe(1);
    const base = target([region('io', 0x04000000, 0x01000000, [])]);
    const d = withHardwareMaps({
      ...base, system: { ...base.system, id: 'nds' }, spaces: [{ ...base.spaces[0], id: 'arm9' }, { ...base.spaces[0], id: 'arm7' }],
    }, [nds]);
    expect(registerAt(d.spaces[0].regions, 0x04000208)?.register.name).toBe('IME');
    expect(registerAt(d.spaces[0].regions, 0x04000130)?.register.bits).toBe(16);
    expect(registerAt(d.spaces[0].regions, 0x04100000)?.register.name).toBe('IPCFIFORECV');
    expect(registerAt(d.spaces[1].regions, 0x04000304)?.register.name).toBe('POWCNT2');
    expect(registerAt(d.spaces[1].regions, 0x04000400)?.register.name).toBe('SOUND0CNT');
  });
});
