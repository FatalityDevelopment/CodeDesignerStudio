// Game artwork (box covers) for the workbench: fetched once from where a console pack says covers are kept (the PS2
// pack: the community ps2-covers repository, by disc serial) and cached in the user data folder, so a cover seen once
// shows offline and is not fetched again.
//
//   GET /api/art?url=<https URL>                         the image (cached); 404 when the source has none
//   GET /api/art/gamedb?console=PS2&serial=SCUS-97275[&title=…]   the game's artwork in PX86's game database
//                                                        (cached); 404 when it has none. The title helps where the
//                                                        database knows a console's games by name (Nintendo's)
//   GET /api/art/folder?folder=&serial=&title=&file=      a cover from a folder of your own (artFolder.ts)
//
// Only https URLs on public hosts are fetched, only images are kept, and at most MAX_BYTES of each. A miss is
// remembered for a day, so a game without a cover does not ask again on every look.
//
// PX86's game database (FatalityDevelopment/PX86, PX86/GameDatabase/GameDB.Network.cs) is an HTTP API: POST
// api/games/resolve with the game's console and serial answers with its record ({console, serial, title, hasArtwork,
// artworkId, ...}, 404 when it does not know the game), and GET api/artworks/<artworkId> is the image. It needs no
// key. PX86_GAMEDB_URL points both somewhere else, as it does for PX86.

import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';
import { mkdir, readFile, stat, writeFile } from 'node:fs/promises';
import type { IncomingMessage, ServerResponse } from 'node:http';
import { isIP } from 'node:net';
import { join } from 'node:path';
import { handleArtFolder } from './artFolder.ts';
import { userDataDir } from './files.ts';

const MAX_BYTES = 8 << 20;
const MISS_MS = 24 * 3600_000;
const AGENT = 'CodeDesignerStudio';
const TYPES: Record<string, string> = { jpg: 'image/jpeg', png: 'image/png', webp: 'image/webp', gif: 'image/gif' };

/** Whether `raw` is an https URL on a public host (no local names or private addresses). */
export function fetchable(raw: string): URL | undefined {
  let url: URL;
  try { url = new URL(raw); } catch { return undefined; }
  if (url.protocol !== 'https:' || url.username || url.password) { return undefined; }
  const host = url.hostname.replace(/^\[|\]$/g, '').toLowerCase();
  if (!host.includes('.') || host.endsWith('.localhost') || host.endsWith('.local') || host.endsWith('.internal')) { return undefined; }
  if (isIP(host)) { return undefined; }
  return url;
}

function cacheDir(): string {
  return join(userDataDir(), 'art');
}

function keyOf(url: string): string {
  return createHash('sha1').update(url).digest('hex');
}

/** Where the image for `url` is kept and as what type, if it is cached. */
async function cached(key: string): Promise<{ path: string; type: string } | undefined> {
  for (const [ext, type] of Object.entries(TYPES)) {
    const path = join(cacheDir(), `${key}.${ext}`);
    if (existsSync(path)) { return { path, type }; }
  }
  return undefined;
}

async function missedRecently(key: string): Promise<boolean> {
  try { return Date.now() - (await stat(join(cacheDir(), `${key}.miss`))).mtimeMs < MISS_MS; } catch { return false; }
}

/** Fetches and caches the image at `url`; undefined when there is none. */
async function download(url: URL, key: string): Promise<{ path: string; type: string } | undefined> {
  return keep(await fetch(url, { redirect: 'follow', headers: { 'User-Agent': AGENT }, signal: AbortSignal.timeout(20_000) }), key);
}

/** Caches the image `res` brings; undefined when it brings none (a 404 or a non-image is remembered as a miss). */
async function keep(res: Response, key: string): Promise<{ path: string; type: string } | undefined> {
  const type = (res.headers.get('content-type') ?? '').split(';')[0].trim().toLowerCase();
  const ext = Object.entries(TYPES).find(([, t]) => t === type)?.[0];
  await mkdir(cacheDir(), { recursive: true });
  if (!res.ok || !ext || Number(res.headers.get('content-length') ?? 0) > MAX_BYTES) {
    await res.body?.cancel();
    if (res.status === 404 || res.ok) { await writeFile(join(cacheDir(), `${key}.miss`), ''); }
    return undefined;
  }
  const body = new Uint8Array(await res.arrayBuffer());
  if (body.length > MAX_BYTES) { return undefined; }
  const path = join(cacheDir(), `${key}.${ext}`);
  await writeFile(path, body);
  return { path, type };
}

/** Where PX86's game database answers. */
export function gameDbBase(): URL {
  const raw = process.env.PX86_GAMEDB_URL || 'http://gamedb.fatalitygaming.net:86/';
  return new URL(raw.endsWith('/') ? raw : `${raw}/`);
}

export interface GameDbQuery { console: string; serial: string; title: string }

/**
 * A game database lookup: its console ("PS2", "NDS") and serial ("SCUS-97275", a DS game code like "AMCE"), upper-cased,
 * if both are shaped like one, and the game's title ("" without one; at most 128 characters).
 */
export function gameDbQuery(consoleName: string, serial: string, title = ''): GameDbQuery | undefined {
  const c = consoleName.trim().toUpperCase();
  const s = serial.trim().toUpperCase();
  if (!/^[A-Z0-9]{1,12}$/.test(c) || !/^[A-Z0-9][A-Z0-9_.-]{2,23}$/.test(s)) { return undefined; }
  return { console: c, serial: s, title: title.replace(/\s+/g, ' ').trim().slice(0, 128) };
}

const REGION = 'USA|Europe|World|Japan|Australia|Korea|Asia|Canada|Brazil|France|Germany|Spain|Italy|UK|EU|NTSC|PAL|U|E|J|W';
const REGION_TAG = new RegExp(String.raw`[([]\s*(?:${REGION})(?:\s*[,/+-]\s*(?:${REGION}))*\s*[)\]]`, 'gi');

/**
 * A title as the game database's name lookups key it (PX86's ImportLookupName): region and revision tags dropped,
 * accents taken off, only letters and digits, lower-case. "Mario Kart DS (USA) (Rev 1)" is "mariokartds".
 */
export function gameDbLookupName(title: string): string {
  return title.replace(REGION_TAG, ' ').replace(/[([]\s*Rev(?:ision)?\s*\d+\s*[)\]]/gi, ' ')
    .normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
}

interface GameDbGame { console?: string; hasArtwork?: boolean; artworkId?: number }

/**
 * The artwork of a game in PX86's game database, as the response bringing the image: the game is resolved by console
 * and serial, then its artwork is fetched. A 404 when the database does not know the game, the game it finds is for
 * another console (or not at all: it answers 400 for a console it has no games for), or it has no artwork; a 503 when
 * the database is unreachable or failing (not remembered as a miss).
 */
export async function gameDbArtwork(q: GameDbQuery, get: typeof fetch = fetch, base = gameDbBase()): Promise<Response> {
  const none = (status: number) => new Response(null, { status });
  const signal = AbortSignal.timeout(20_000);
  let found: Response;
  try {
    found = await get(new URL('api/games/resolve', base), {
      method: 'POST', signal,
      headers: { 'Content-Type': 'application/json', 'User-Agent': AGENT },
      body: JSON.stringify({ console: q.console, region: '', serial: q.serial, title: q.title, lookupName: gameDbLookupName(q.title), hashes: [] }),
    });
  } catch { return none(503); }
  if (!found.ok) { await found.body?.cancel(); return none(found.status === 404 || found.status === 400 ? 404 : 503); }
  let game: GameDbGame;
  try { game = await found.json() as GameDbGame; } catch { return none(503); }
  const id = Number(game?.artworkId);
  if (!game || String(game.console ?? '').toUpperCase() !== q.console || !game.hasArtwork || !Number.isSafeInteger(id) || id <= 0) { return none(404); }
  try {
    return await get(new URL(`api/artworks/${id}`, base), { headers: { 'User-Agent': AGENT }, signal });
  } catch { return none(503); }
}

/** Serves the image for `key`: from the cache, else from `fetchImage` (unless it was missed recently), else a 404. */
async function serveImage(res: ServerResponse, key: string, fetchImage: () => Promise<{ path: string; type: string } | undefined>): Promise<void> {
  try {
    let image = await cached(key);
    if (!image && !(await missedRecently(key))) { image = await fetchImage(); }
    if (!image) { res.writeHead(404, { 'Cache-Control': 'no-store' }).end(); return; }
    res.writeHead(200, { 'Content-Type': image.type, 'Cache-Control': 'private, max-age=604800' }).end(await readFile(image.path));
  } catch {
    // Offline, or the source is down: no picture this time.
    res.writeHead(404, { 'Cache-Control': 'no-store' }).end();
  }
}

export async function handleArtRoutes(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  if (req.method !== 'GET') { return false; }
  if (url.pathname === '/api/art') {
    const target = fetchable(url.searchParams.get('url') ?? '');
    if (!target) { res.writeHead(400, { 'Content-Type': 'text/plain' }).end('An https URL on a public host.'); return true; }
    const key = keyOf(target.href);
    await serveImage(res, key, () => download(target, key));
    return true;
  }
  if (url.pathname === '/api/art/gamedb') {
    const q = gameDbQuery(url.searchParams.get('console') ?? '', url.searchParams.get('serial') ?? '', url.searchParams.get('title') ?? '');
    if (!q) { res.writeHead(400, { 'Content-Type': 'text/plain' }).end('A console (PS2) and a serial (SCUS-97275).'); return true; }
    const base = gameDbBase();
    const key = keyOf(`${base.href}#${q.console}/${q.serial}/${q.title}`);
    await serveImage(res, key, async () => keep(await gameDbArtwork(q, fetch, base), key));
    return true;
  }
  if (url.pathname === '/api/art/folder') { await handleArtFolder(res, url); return true; }
  return false;
}
