import { describe, expect, it } from 'vitest';
import { parseSnapshot } from './snapshotStore';

describe('saved snapshots', () => {
  it('read their snapshot.json, keeping file names inside the folder', () => {
    const s = parseSnapshot('C:/snaps/SCUS-97275/one', JSON.stringify({
      name: 'Before the boss', notes: 'Ammo 30', taken: 1764600000000, frame: 120,
      game: { console: 'ps2', serial: 'SCUS-97275' },
      regions: [{ space: 'ee-ram', address: 0, length: 33554432, file: '../../evil/ee-ram.bin' }, { space: 5, file: 'x' }],
      screenshot: 'screenshot.png',
    }));
    expect(s.name).toBe('Before the boss');
    expect(s.regions).toEqual([{ space: 'ee-ram', address: 0, length: 33554432, file: 'ee-ram.bin' }]);
    expect(s.frame).toBe(120);
    expect(s.screenshot).toBe('screenshot.png');
    expect(s.state).toBeUndefined();
  });

  it('keep the machine state they hold, its file inside the folder', () => {
    const s = parseSnapshot('C:/snaps/SCUS-97275/two', JSON.stringify({ name: 'Mission', regions: [], state: '../machine.state' }));
    expect(s.state).toBe('machine.state');
  });

  it('name an unnamed snapshot by its folder', () => {
    expect(parseSnapshot('C:/snaps/x/2026-12-01 10-00-00 Boss', '{}').name).toBe('2026-12-01 10-00-00 Boss');
  });
});
