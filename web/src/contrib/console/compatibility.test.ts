import { describe, expect, it } from 'vitest';
import { compatGames, parseCompat, serializeCompat } from './compatibility';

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

  it('keeps the name and emulator of games the pack does not list', () => {
    const file = parseCompat(JSON.stringify({ games: { AMCE: { status: 'ingame', title: 'Mario Kart DS', region: 'USA', emulator: 'NdsEmulator', version: '0.2.0', notes: '' } } }));
    expect(file.games.AMCE).toEqual({ status: 'ingame', title: 'Mario Kart DS', region: 'USA', emulator: 'NdsEmulator', version: '0.2.0' });
    expect(parseCompat(serializeCompat(file))).toEqual(file);
  });
});

describe("a console's games on the compatibility page", () => {
  const listed = [{ serial: 'SLUS-21693', title: 'Listed' }];
  it("are the pack's list, then games only the file has, then the running game", () => {
    const file = parseCompat(JSON.stringify({ games: { 'SLUS-21693': { status: 'perfect' }, AMCE: { status: 'menus', title: 'Mario Kart DS' }, ZZZZ: { status: 'nothing' } } }));
    expect(compatGames(listed, file, { serial: 'ASME', title: 'Super Mario 64 DS' })).toEqual([
      listed[0], { serial: 'AMCE', title: 'Mario Kart DS' }, { serial: 'ZZZZ', title: 'ZZZZ' }, { serial: 'ASME', title: 'Super Mario 64 DS' },
    ]);
    // The running game once, when the list or the file has it.
    expect(compatGames(listed, file, { serial: 'slus_216.93', title: 'Listed' })).toHaveLength(3);
  });
  it('start empty for a console whose pack lists none, and wait for a list that loads', () => {
    expect(compatGames([], null)).toEqual([]);
    expect(compatGames(undefined, null)).toBeUndefined();
  });
});
