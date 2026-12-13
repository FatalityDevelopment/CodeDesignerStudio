import { describe, expect, it } from 'vitest';
import { registerConsole, type ConsoleInfo } from './consoles';
import { userSettings } from './configuration';
import { ARTWORK_FOLDERS_SETTING, artworkFolders, coverSerialIn, coverUrl, coverUrls, normalizeSerial, serialIn } from './gameInfo';

describe('game serials', () => {
  it('are written as cover sources and game lists write them', () => {
    for (const s of ['SLUS_216.93', 'slus-21693', 'SLUS21693', ' SLUS_21693 ']) { expect(normalizeSerial(s)).toBe('SLUS-21693'); }
    expect(normalizeSerial('CUSA07691')).toBe('CUSA-07691');
    expect(normalizeSerial('not a serial')).toBe('NOT A SERIAL');
  });

  it('are found in file names', () => {
    expect(serialIn('007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt')).toBe('SLUS-20265');
    expect(serialIn('SOCOM II SCUS-97275.txt')).toBe('SCUS-97275');
    expect(serialIn('007_ Nightfire.CMP.txt')).toBeUndefined();
  });
});

describe('game covers', () => {
  const consoleOf = (id: string, more: Partial<ConsoleInfo>): ConsoleInfo =>
    ({ id, name: id, games: [], firmware: [], emulators: [], controllers: [], packId: id, ...more });
  const query = (url: string) => Object.fromEntries(new URL(url, 'http://studio').searchParams);

  it("come from PX86's game database first, then the pack's cover source, by normalized serial", () => {
    const pack = registerConsole(consoleOf('gdb-ps2', {
      gameDb: 'PS2', covers: 'https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/{serial}.jpg',
    }));
    try {
      const [gameDb, covers, ...rest] = coverUrls('gdb-ps2', 'scus_972.75');
      expect(rest).toEqual([]);
      expect(gameDb.startsWith('/api/art/gamedb?')).toBe(true);
      expect(query(gameDb)).toEqual({ console: 'PS2', serial: 'SCUS-97275' });
      expect(covers.startsWith('/api/art?')).toBe(true);
      expect(query(covers)).toEqual({ url: 'https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/SCUS-97275.jpg' });
    } finally { pack.dispose(); }
  });

  it('are asked of the database with the title too, for a DS game by its game code', () => {
    const pack = registerConsole(consoleOf('gdb-nds', { gameDb: 'NDS' }));
    try {
      expect(coverUrls('gdb-nds', 'AMCE', ' MARIOKART DS ').map(query)).toEqual([{ console: 'NDS', serial: 'AMCE', title: 'MARIOKART DS' }]);
      expect(coverUrls('gdb-nds', 'AMCE', '  ').map(query)).toEqual([{ console: 'NDS', serial: 'AMCE' }]);
    } finally { pack.dispose(); }
  });

  it('come from whichever source a pack has, and from none without a serial or a known console', () => {
    const onlyDb = registerConsole(consoleOf('gdb-only', { gameDb: 'GC' }));
    const onlyCovers = registerConsole(consoleOf('covers-only', { covers: 'https://example.com/{serial}.png' }));
    const neither = registerConsole(consoleOf('neither', {}));
    try {
      expect(coverUrls('gdb-only', 'GALE01').map(query)).toEqual([{ console: 'GC', serial: 'GALE01' }]);
      expect(coverUrls('covers-only', 'SLUS-20946').map(query)).toEqual([{ url: 'https://example.com/SLUS-20946.png' }]);
      expect(coverUrls('neither', 'SLUS-20946')).toEqual([]);
      expect(coverUrls('gdb-only', undefined)).toEqual([]);
      expect(coverUrls('gdb-only', '  ')).toEqual([]);
      expect(coverUrls('no-such-console', 'SLUS-20946')).toEqual([]);
    } finally { onlyDb.dispose(); onlyCovers.dispose(); neither.dispose(); }
  });

  it('come from your artwork folders for the console first, by file name, serial and title', () => {
    const pack = registerConsole(consoleOf('nds', { gameDb: 'NDS' }));
    userSettings.set({ [ARTWORK_FOLDERS_SETTING]: [
      { console: 'NDS', folder: ' F:\\Games\\Art\\NDS ' },
      { console: 'ps2', folder: 'F:\\Games\\Art\\PS2' },
      { console: 'nds', folder: '' },
      { folder: 'F:\\no console' },
    ] });
    try {
      expect(artworkFolders('nds')).toEqual(['F:\\Games\\Art\\NDS']);
      const urls = coverUrls('nds', 'AMCE', 'MARIOKART DS', 'D:\\roms\\Mario Kart DS (USA).nds');
      expect(urls.map(u => u.split('?')[0])).toEqual(['/api/art/folder', '/api/art/gamedb']);
      expect(query(urls[0])).toEqual({ folder: 'F:\\Games\\Art\\NDS', serial: 'AMCE', title: 'MARIOKART DS', file: 'D:\\roms\\Mario Kart DS (USA).nds' });
      // A game known only by its title still looks in the folder.
      expect(coverUrls('nds', undefined, 'Mario Kart DS').map(query)).toEqual([{ folder: 'F:\\Games\\Art\\NDS', title: 'Mario Kart DS' }]);
      expect(coverUrls('nds', undefined)).toEqual([]);
    } finally { pack.dispose(); userSettings.set({}); }
  });

  it('come from no folder when the setting is not a list', () => {
    userSettings.set({ [ARTWORK_FOLDERS_SETTING]: { nds: 'F:\\Games\\Art\\NDS' } });
    try { expect(artworkFolders('nds')).toEqual([]); } finally { userSettings.set({}); }
  });
});

describe('cover sources', () => {
  it('put the serial, or its first characters, in the URL', () => {
    expect(coverUrl('https://covers.example/{serial:2}/{serial}.jpg', 'MS00402A')).toBe('https://covers.example/MS/MS00402A.jpg');
    expect(coverUrl('https://covers.example/{serial}.jpg', 'SLUS-21693')).toBe('https://covers.example/SLUS-21693.jpg');
  });

  it('with an index, fall back to another release of the game, the same region first', () => {
    const index = { game: 5, serials: ['MS00402A', 'MS00403E', 'MS00406J', 'MS10004W'] };
    expect(coverSerialIn(index, 'MS00403E')).toBe('MS00403E');
    expect(coverSerialIn(index, 'MS00405E')).toBe('MS00403E');
    expect(coverSerialIn(index, 'MS00401W')).toBe('MS00402A');
    expect(coverSerialIn(index, 'MS10010W')).toBe('MS10004W');
    expect(coverSerialIn(index, 'EA00101A')).toBeUndefined();
    expect(coverSerialIn(undefined, 'MS00402A')).toBeUndefined();
  });
});
