import { describe, expect, it } from 'vitest';
import { indexLabels, parseFormats, serializeFormats, setFileName } from './labelSets';
import { parseLabelSet, serializeLabelSet, setSpace, type LabelSetData } from './labelModel';

describe('label sets', () => {
  it('index a set: root labels only, hidden ones left out, functions named FNC_', () => {
    const set: LabelSetData = {
      setName: 'SOCOM2_r0004', isBuiltIn: false, isSystem: false, entries: [
        { address: '0x001A2110', name: 'GsVsyncWait', type: 'Function', comment: 'Polls GS_CSR' },
        { address: '0x0044D648', name: 'PlayerPtr', type: 'Pointer' },
        { address: '0x0044D648:+0x0014', parentAddress: '0x0044D648', offset: 20, name: 'Name' },
        { address: '0x00300000', name: 'secret', hidden: true },
      ],
    };
    expect(indexLabels(set).map(l => [l.address, l.name, l.kind, l.detail])).toEqual([
      [0x1a2110, 'FNC_GsVsyncWait', 'function', 'Polls GS_CSR'],
      [0x44d648, 'PlayerPtr', 'data', 'SOCOM2_r0004'],
    ]);
  });

  it('keep data formats one a line in address order, and read them back', () => {
    const text = serializeFormats([
      { space: 'ee', address: 0x200, length: 8, kind: 'dword' },
      { space: 'ee', address: 0x100, length: 4, kind: 'word' },
    ], 'SCUS-97275');
    expect(text).toContain('"formats": [\n    {"space":"ee","address":"0x00000100","length":4,"kind":"word"},');
    expect(parseFormats(text)).toEqual([
      { space: 'ee', address: 0x100, length: 4, kind: 'word' },
      { space: 'ee', address: 0x200, length: 8, kind: 'dword' },
    ]);
    expect(parseFormats(JSON.stringify({ formats: [{ space: 'ee', address: '0x10', length: 4, kind: 'int' }] }))).toEqual([]);
    expect(serializeFormats([], 'X')).toBe('{\n  "game": "X",\n  "formats": []\n}\n');
  });

  it('index a set in its own space: Code Designer\'s IOP sets in IOP RAM, the rest in the EE', () => {
    const entries = [{ address: '0x00006338', name: 'imp_CpuSuspendIntr' }];
    const iop: LabelSetData = { setName: 'IOP: intrman', isBuiltIn: false, isSystem: true, entries };
    expect(setSpace(iop)).toBe('iop-ram');
    expect(indexLabels(iop)).toMatchObject([{ space: 'iop-ram', address: 0x6338, name: 'imp_CpuSuspendIntr' }]);
    expect(indexLabels({ ...iop, setName: 'intrman' })[0].space).toBe('ee');
    expect(indexLabels({ ...iop, setName: 'intrman', space: 'iop-ram' })[0].space).toBe('iop-ram');
    // The space is kept in the file only when it is not the EE's.
    expect(JSON.parse(serializeLabelSet({ ...iop, space: 'iop-ram' })).space).toBe('iop-ram');
    expect(JSON.parse(serializeLabelSet({ ...iop, space: 'ee' }))).not.toHaveProperty('space');
    expect(parseLabelSet(serializeLabelSet({ ...iop, setName: 'x', space: 'iop-ram' }), 'x').space).toBe('iop-ram');
  });

  it('name set files safely', () => {
    expect(setFileName('SOCOM2_r0004')).toBe('SOCOM2_r0004.json');
    expect(setFileName('IOP: cdvdman')).toBe('IOP_ cdvdman.json');
    expect(setFileName('  ')).toBe('user.json');
  });
});
