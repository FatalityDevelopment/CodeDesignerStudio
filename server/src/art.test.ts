import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fetchable, gameDbArtwork, gameDbBase, gameDbLookupName, gameDbQuery } from './art.ts';

test('artwork is fetched only from https URLs on public hosts', () => {
  assert.equal(fetchable('https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/SCUS-97275.jpg')?.hostname, 'raw.githubusercontent.com');
  for (const bad of ['http://example.com/a.jpg', 'https://localhost/a.jpg', 'https://127.0.0.1/a.jpg', 'https://[::1]/a.jpg',
    'https://router/a.jpg', 'https://nas.local/a.jpg', 'https://user:pw@example.com/a.jpg', 'file:///C:/a.jpg', 'not a url']) {
    assert.equal(fetchable(bad), undefined, bad);
  }
});

test('game database lookups take a console and a serial shaped like one', () => {
  assert.deepEqual(gameDbQuery(' ps2 ', 'scus-97275'), { console: 'PS2', serial: 'SCUS-97275', title: '' });
  assert.deepEqual(gameDbQuery('nds', 'amce', ' MARIOKART  DS '), { console: 'NDS', serial: 'AMCE', title: 'MARIOKART DS' });
  assert.equal(gameDbQuery('NDS', 'AMCE', 'x'.repeat(300))?.title.length, 128);
  for (const [c, s] of [['', 'SCUS-97275'], ['PS2', ''], ['PS 2', 'SCUS-97275'], ['PS2', '../etc'], ['PS2', 'SCUS 97275'], ['PS2', 'x'.repeat(30)]]) {
    assert.equal(gameDbQuery(c, s), undefined, `${c} ${s}`);
  }
});

/**
 * A stand-in for PX86's game database: `games` by serial or lookup name, `art` by artwork id, and the requests it saw.
 * Like the real one it answers 400 for a console it has no games for.
 */
function fakeGameDb(games: Record<string, object>, art: Record<number, string> = {}, status?: number, consoles = ['PS2', 'PS1', 'GBA']) {
  const seen: string[] = [];
  const get = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = new URL(String(input));
    seen.push(`${init?.method ?? 'GET'} ${url.pathname}${init?.body ? ` ${init.body as string}` : ''}`);
    if (status) { return new Response('down', { status }); }
    if (url.pathname === '/api/games/resolve') {
      const asked = JSON.parse(String(init?.body)) as { console: string; serial: string; lookupName: string };
      if (!consoles.includes(asked.console)) { return Response.json('Invalid game identifier.', { status: 400 }); }
      const game = games[asked.serial] ?? (asked.lookupName ? games[asked.lookupName] : undefined);
      return game ? Response.json(game) : new Response(null, { status: 404 });
    }
    const id = Number(/^\/api\/artworks\/(\d+)$/.exec(url.pathname)?.[1]);
    return art[id] ? new Response(art[id], { headers: { 'Content-Type': 'image/png' } }) : new Response(null, { status: 404 });
  }) as typeof fetch;
  return { get, seen };
}

const base = new URL('http://gamedb.test:86/');
const socom = { id: 10709, console: 'PS2', region: 'USA', serial: 'SCUS-97275', title: 'SOCOM II: U.S. Navy SEALs', hasArtwork: true, artworkId: 6907, matchType: 'serial' };

test('a game is resolved by console and serial, then its artwork is fetched', async () => {
  const db = fakeGameDb({ 'SCUS-97275': socom }, { 6907: 'png bytes' });
  const res = await gameDbArtwork({ console: 'PS2', serial: 'SCUS-97275', title: '' }, db.get, base);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get('content-type'), 'image/png');
  assert.equal(await res.text(), 'png bytes');
  assert.equal(db.seen.length, 2);
  assert.match(db.seen[0], /^POST \/api\/games\/resolve /);
  assert.deepEqual(JSON.parse(db.seen[0].slice('POST /api/games/resolve '.length)), { console: 'PS2', region: '', serial: 'SCUS-97275', title: '', lookupName: '', hashes: [] });
  assert.equal(db.seen[1], 'GET /api/artworks/6907');
});

test('a game the database does not know, has no artwork for, or finds for another console has none', async () => {
  const db = fakeGameDb({
    'SLUS-00001': { ...socom, serial: 'SLUS-00001', hasArtwork: false, artworkId: 0 },
    'SLUS-00002': { ...socom, serial: 'SLUS-00002', console: 'PS1' },
  });
  for (const serial of ['SLUS-99999', 'SLUS-00001', 'SLUS-00002']) {
    assert.equal((await gameDbArtwork({ console: 'PS2', serial, title: '' }, db.get, base)).status, 404, serial);
  }
  assert.ok(db.seen.every(r => r.startsWith('POST')), 'no artwork is fetched for them');
});

test('titles are keyed as the database keys names', () => {
  assert.equal(gameDbLookupName('Mario Kart DS (USA) (Rev 1)'), 'mariokartds');
  assert.equal(gameDbLookupName('MARIOKART DS'), 'mariokartds');
  assert.equal(gameDbLookupName('Pokémon: Emerald Version [Europe, USA]'), 'pokemonemeraldversion');
  assert.equal(gameDbLookupName('Final Fantasy III (Japan) (Demo)'), 'finalfantasyiiidemo');
  assert.equal(gameDbLookupName(''), '');
});

test('a Nintendo DS game is asked for by its game code and title, and found by name', async () => {
  const kart = { id: 1, console: 'NDS', region: 'USA', serial: '', title: 'Mario Kart DS', hasArtwork: true, artworkId: 42, matchType: 'name' };
  const db = fakeGameDb({ mariokartds: kart }, { 42: 'kart cover' }, undefined, ['NDS']);
  const res = await gameDbArtwork({ console: 'NDS', serial: 'AMCE', title: 'MARIOKART DS' }, db.get, base);
  assert.equal(res.status, 200);
  assert.equal(await res.text(), 'kart cover');
  assert.deepEqual(JSON.parse(db.seen[0].slice('POST /api/games/resolve '.length)),
    { console: 'NDS', region: '', serial: 'AMCE', title: 'MARIOKART DS', lookupName: 'mariokartds', hashes: [] });
});

test('a console the database has no games for (it answers 400) has no artwork, remembered as a miss', async () => {
  const db = fakeGameDb({}, {}, undefined, ['PS2']);
  assert.equal((await gameDbArtwork({ console: 'NDS', serial: 'AMCE', title: 'MARIOKART DS' }, db.get, base)).status, 404);
});

test('a database that is down or unreachable is not taken for a miss', async () => {
  assert.equal((await gameDbArtwork({ console: 'PS2', serial: 'SCUS-97275', title: '' }, fakeGameDb({}, {}, 503).get, base)).status, 503);
  assert.equal((await gameDbArtwork({ console: 'PS2', serial: 'SCUS-97275', title: '' }, fakeGameDb({}, {}, 500).get, base)).status, 503);
  const offline = (async () => { throw new TypeError('fetch failed'); }) as typeof fetch;
  assert.equal((await gameDbArtwork({ console: 'PS2', serial: 'SCUS-97275', title: '' }, offline, base)).status, 503);
});

test('the database is PX86\'s unless PX86_GAMEDB_URL says otherwise', () => {
  const saved = process.env.PX86_GAMEDB_URL;
  try {
    delete process.env.PX86_GAMEDB_URL;
    assert.equal(gameDbBase().href, 'http://gamedb.fatalitygaming.net:86/');
    process.env.PX86_GAMEDB_URL = 'http://127.0.0.1:8686';
    assert.equal(new URL('api/games/resolve', gameDbBase()).href, 'http://127.0.0.1:8686/api/games/resolve');
  } finally {
    if (saved === undefined) { delete process.env.PX86_GAMEDB_URL; } else { process.env.PX86_GAMEDB_URL = saved; }
  }
});
