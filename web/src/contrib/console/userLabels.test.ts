import { describe, expect, it } from 'vitest';
import { parseLabels, serializeLabels } from './userLabels';

describe('user labels', () => {
  it('write one label a line in address order, addresses in hex, and read them back', () => {
    const text = serializeLabels([
      { space: 'ee', address: 0x1a3b60, name: 'WaitSemaWrapper', kind: 'function' },
      { space: 'ee', address: 0x100000, name: 'start' },
      { space: 'iop-ram', address: 0x2b86c, name: 'cdvd_poll', size: 32 },
    ], 'SCUS-97275');
    expect(text.split('\n').filter(l => l.includes('"name"'))).toEqual([
      '    {"space":"ee","address":"0x00100000","name":"start"},',
      '    {"space":"ee","address":"0x001A3B60","name":"WaitSemaWrapper","kind":"function"},',
      '    {"space":"iop-ram","address":"0x0002B86C","name":"cdvd_poll","size":32}',
    ]);
    const back = parseLabels(text);
    expect(back.map(l => [l.space, l.address, l.name])).toEqual([
      ['ee', 0x100000, 'start'], ['ee', 0x1a3b60, 'WaitSemaWrapper'], ['iop-ram', 0x2b86c, 'cdvd_poll'],
    ]);
    expect(back[1].kind).toBe('function');
  });

  it('skip entries that are not labels', () => {
    const text = JSON.stringify({ labels: [{ space: 'ee', address: 'zz', name: 'x' }, { space: 'ee', address: '0x10', name: '' }, { address: '0x10', name: 'y' }, { space: 'ee', address: '10', name: 'ok' }] });
    expect(parseLabels(text).map(l => [l.address, l.name])).toEqual([[0x10, 'ok']]);
    expect(parseLabels('{}')).toEqual([]);
    expect(serializeLabels([], 'SCUS-97275')).toBe('{\n  "game": "SCUS-97275",\n  "labels": []\n}\n');
  });
});
