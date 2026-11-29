import { describe, expect, it } from 'vitest';
import { exportName, exportTables, scanIopRam, type IopExportNames } from './iopModules';
import exportsText from '../knowledge/iop-exports.json?raw';

const names: IopExportNames = {
  format: 1, common: { 0: 'start', 2: 'shutdown' }, modules: { cdvdman: { 2: 'sceCdStandby', 6: 'sceCdRead' } },
};

/** A small IOP RAM with little-endian words (and 8-character names) written at offsets. */
function ram(writes: Array<[number, Array<number | string>]>): Uint8Array {
  const out = new Uint8Array(0x1000);
  for (const [at, words] of writes) {
    let k = at;
    for (const w of words) {
      if (typeof w === 'string') { for (let i = 0; i < 8; i++) { out[k++] = w.charCodeAt(i) || 0; } continue; }
      out[k++] = w & 0xff; out[k++] = (w >>> 8) & 0xff; out[k++] = (w >>> 16) & 0xff; out[k++] = (w >>> 24) & 0xff;
    }
  }
  return out;
}

const whole = [{ name: 'mod', start: 0, length: 0x1000 }];

describe('IOP module labels', () => {
  it('name exports of a table still holding its magic', () => {
    const memory = ram([[0x100, [0x41c00000, 0, 0x0101, 'cdvdman', 0x800, 0x810, 0x8000_0820, 0]]]);
    const labels = scanIopRam(memory, [{ name: 'cdvd_driver', start: 0x100, length: 0x100 }], names);
    expect(labels.map(l => [l.address, l.name])).toEqual([[0x800, 'start'], [0x810, 'cdvdman_1'], [0x820, 'sceCdStandby']]);
    expect(labels[0].detail).toBe('cdvdman export 0 (in cdvd_driver)');
  });

  it('find registered tables through their chain', () => {
    const memory = ram([
      // sysmem: first registered (prev 0), no importers.
      [0x100, [0, 0, 0x0101, 'sysmem', 0x900, 0]],
      // mcman: prev is sysmem's table, caller an import table at 0x300.
      [0x200, [0x100, 0x300, 0x0207, 'mcman', 0x910, 0x914, 0]],
      [0x300, [0x41e00000, 0, 0x0101, 'mcman', 0x03e00008, 0x24000001, 0, 0]],
      // Looks like a table, but its prev leads to nothing.
      [0x400, [0x500, 0, 0x0101, 'fake', 0x920, 0]],
    ]);
    const tables = exportTables(memory, whole);
    expect([...tables].map(([at, t]) => [at, t.library, t.exports.length])).toEqual([[0x100, 'sysmem', 1], [0x200, 'mcman', 2]]);
  });

  it('give exports sharing a function one label', () => {
    const memory = ram([[0x100, [0, 0, 0x0101, 'mcman', 0x900, 0x940, 0x940, 0x940, 0]]]);
    const labels = scanIopRam(memory, whole, names);
    expect(labels.map(l => [l.address, l.name, l.detail])).toEqual([
      [0x900, 'start', 'mcman export 0 (in mod)'], [0x940, 'mcman_1', 'mcman exports 1, 2, 3 (in mod)'],
    ]);
  });

  it('name imports at their stubs, linked or not', () => {
    const memory = ram([[0x80, [0x41e00000, 0, 0x0101, 'cdvdman', 0x03e00008, 0x24000006, 0x0800_8400, 0x24000099, 0, 0]]]);
    const labels = scanIopRam(memory, [{ name: 'mcman', start: 0x80, length: 0x40 }], names);
    expect(labels.map(l => [l.address, l.name, l.size])).toEqual([[0x94, 'sceCdRead', 8], [0x9c, 'cdvdman_153', 8]]);
    expect(labels[0].detail).toBe('mcman import of cdvdman 6');
  });

  it('pass over what only looks like a table', () => {
    // A name that is not printable; an export "pointer" past IOP RAM; a caller that is not an import table.
    const memory = ram([
      [0x000, [0x41e00000, 0, 0, 0x01020304, 0x05060708, 0x03e00008, 0x24000001]],
      [0x100, [0x41c00000, 0, 0, 'lib', 0x1234_5678, 0]],
      [0x200, [0, 0x600, 0, 'lib', 0x900, 0]],
    ]);
    expect(scanIopRam(memory, whole, names)).toEqual([]);
  });

  it('read the pack list', () => {
    const list = JSON.parse(exportsText) as IopExportNames;
    expect(exportName(list, 'cdvdman', 6)).toBe('sceCdRead');
    expect(exportName(list, 'secrman', 6)).toBe('SecrAuthCard');
    expect(exportName(list, 'sysmem', 0)).toBe('start');
    expect(Object.keys(list.modules).length).toBeGreaterThan(40);
  });
});
