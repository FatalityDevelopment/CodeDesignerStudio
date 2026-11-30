import { describe, expect, it } from 'vitest';
import { labelAt } from './labels';
import { layerOf, showSymbols, symbolLabels, type CdpSymbol } from './symbols';

const symbol = (name: string, address: number, source: string, kind = 'SYMBOL_KIND_FUNCTION', size = 0): CdpSymbol =>
  ({ name, address: { space: 'ee', address }, size, kind, source });

describe('symbols', () => {
  it('go in the layer their source belongs to', () => {
    expect(layerOf('elf')).toBe('game');
    expect(layerOf('os:kernel')).toBe('os');
    expect(layerOf('os:syscalls')).toBe('os');
    expect(layerOf('codedesigner')).toBe('user');
  });

  it('become labels by source, and go when their source does', () => {
    const labels = symbolLabels([symbol('main', 0x100000, 'elf'), symbol('CreateThread', 0x80001000, 'os:kernel', 'SYMBOL_KIND_FUNCTION', 16)]);
    expect([...labels.keys()]).toEqual(['elf', 'os:kernel']);
    expect(labels.get('os:kernel')![0]).toMatchObject({ space: 'ee', name: 'CreateThread', kind: 'function', size: 16, detail: 'os:kernel' });

    showSymbols([symbol('main', 0x100000, 'elf'), symbol('iSignalSema', 0x120000, 'os:syscalls')]);
    expect(labelAt('ee', 0x120000)).toMatchObject({ name: 'iSignalSema', layer: 'os' });
    expect(labelAt('ee', 0x100000)?.layer).toBe('game');
    showSymbols([symbol('main', 0x100000, 'elf')]);
    expect(labelAt('ee', 0x120000)).toBeUndefined();
    showSymbols([]);
    expect(labelAt('ee', 0x100000)).toBeUndefined();
  });
});
