import { describe, expect, it } from 'vitest';
import { entryOf, treeRows } from './labelManager';
import type { LabelSetData } from './labelModel';

const form = (over: Record<string, unknown>) => ({
  offset: '', address: '', name: '', comment: '', type: 'Address', valueType: '', dynamic: false, hidden: false,
  argRegs: '', returnRegs: '', elementStride: '', elementCount: '', nodeNextOffset: '', nodeSize: '', ...over,
}) as Parameters<typeof entryOf>[0];

describe('label manager', () => {
  it('turn the form into an entry, or say what is wrong', () => {
    expect(entryOf(form({ address: '1c8a00', name: 'ApplyDamage', type: 'Function', argRegs: 'a0=target, a1=amount', returnRegs: 'v0=hp' }))).toEqual({
      address: '0x001C8A00', parentAddress: undefined, offset: undefined, name: 'ApplyDamage', comment: undefined, type: 'Function',
      valueType: undefined, dynamic: false, hidden: false, argRegs: ['a0=target', 'a1=amount'], returnRegs: ['v0=hp'],
      elementStride: undefined, elementCount: undefined, nodeNextOffset: undefined, nodeSize: undefined,
    });
    const member = entryOf(form({ parent: '0x0044D648', offset: '0x14', name: 'Name', type: 'String' }));
    expect(typeof member !== 'string' && [member.address, member.offset]).toEqual(['0x0044D648:+0x0014', 20]);
    expect(entryOf(form({ address: '0x100', name: '' }))).toMatch(/name/);
    expect(entryOf(form({ address: 'zz', name: 'x' }))).toMatch(/address/);
    expect(entryOf(form({ parent: '0x100', offset: 'q', name: 'x' }))).toMatch(/offset/);
  });

  it('list a set as a tree: roots sorted, members under the expanded ones by offset', () => {
    const set: LabelSetData = {
      setName: 's', isBuiltIn: false, isSystem: false, entries: [
        { address: '0x00200000', name: 'B' },
        { address: '0x00100000', name: 'A', type: 'Pointer' },
        { address: '0x00100000:+0x0008', parentAddress: '0x00100000', offset: 8, name: 'second' },
        { address: '0x00100000:+0x0000', parentAddress: '0x00100000', offset: 0, name: 'first' },
      ],
    };
    const all = () => true;
    expect(treeRows(set, 'address', false, new Set(), all).map(r => [r.entry.name, r.depth, r.children])).toEqual([['A', 0, 2], ['B', 0, 0]]);
    expect(treeRows(set, 'address', false, new Set(['0x00100000']), all).map(r => r.entry.name)).toEqual(['A', 'first', 'second', 'B']);
    expect(treeRows(set, 'name', true, new Set(), all).map(r => r.entry.name)).toEqual(['B', 'A']);
    expect(treeRows(set, 'address', false, new Set(), e => e.name === 'B').map(r => r.entry.name)).toEqual(['B']);
  });
});
