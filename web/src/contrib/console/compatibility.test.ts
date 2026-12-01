import { describe, expect, it } from 'vitest';
import { parseCompat, serializeCompat } from './compatibility';

describe('the compatibility list', () => {
  it('keeps known statuses by normalized serial, sorted, and drops broken entries', () => {
    const file = parseCompat(JSON.stringify({
      emulator: 'Ps2Emulator',
      games: { 'SLUS_216.93': { status: 'playable', notes: 'Fine', tested: '2026-12-01', version: '0.1.0' }, 'SCUS-97275': { status: 'menus' }, 'SLES-50000': { status: 'great' }, 'SLES-50001': null },
    }));
    expect(Object.keys(file.games)).toEqual(['SLUS-21693', 'SCUS-97275']);
    expect(file.games['SLUS-21693']).toEqual({ status: 'playable', notes: 'Fine', tested: '2026-12-01', version: '0.1.0' });
    const text = serializeCompat(file);
    expect(text.indexOf('SCUS-97275')).toBeLessThan(text.indexOf('SLUS-21693'));
    expect(parseCompat(text)).toEqual(file);
  });
});
