import { describe, expect, it } from 'vitest';
import { createLabelSet, labelAt, labelCount, labelNear, labelText } from './labels';

describe('labels', () => {
  it('let higher layers win and fall back when they go', () => {
    const os = createLabelSet('os', 'os', 'BIOS');
    const user = createLabelSet('mine', 'user', 'Me');
    os.update([{ space: 'ee', address: 0x100, name: 'SifInit' }, { space: 'ee', address: 0x200, name: 'other' }]);
    user.update([{ space: 'ee', address: 0x100, name: 'myInit' }]);
    expect(labelAt('ee', 0x100)?.name).toBe('myInit');
    expect(labelAt('ee', 0x100)?.layer).toBe('user');
    expect(labelAt('iop-ram', 0x100)).toBeUndefined();
    user.dispose();
    expect(labelAt('ee', 0x100)?.name).toBe('SifInit');
    expect(labelCount()).toBe(2);
    os.dispose();
    expect(labelAt('ee', 0x100)).toBeUndefined();
  });

  it('name addresses inside a label, up to its size or a limit', () => {
    const set = createLabelSet('m', 'modules', 'IOP modules');
    set.update([{ space: 'iop-ram', address: 0x1000, name: 'sceCdRead' }, { space: 'iop-ram', address: 0x3000, name: 'stub', size: 8 }]);
    expect(labelText(labelNear('iop-ram', 0x1014)!)).toBe('sceCdRead+0x14');
    expect(labelText(labelNear('iop-ram', 0x1000)!)).toBe('sceCdRead');
    expect(labelNear('iop-ram', 0x0fff)).toBeUndefined();
    expect(labelNear('iop-ram', 0x2001)).toBeUndefined();
    expect(labelNear('iop-ram', 0x3008)).toBeUndefined();
    set.dispose();
  });

  it('replace a set with the same id', () => {
    const a = createLabelSet('same', 'game', 'A');
    a.update([{ space: 'ee', address: 4, name: 'a' }]);
    const b = createLabelSet('same', 'game', 'B');
    expect(labelAt('ee', 4)).toBeUndefined();
    a.update([{ space: 'ee', address: 4, name: 'stale' }]);
    expect(labelAt('ee', 4)).toBeUndefined();
    a.dispose();
    b.update([{ space: 'ee', address: 4, name: 'b' }]);
    expect(labelAt('ee', 4)?.name).toBe('b');
    b.dispose();
  });
});
