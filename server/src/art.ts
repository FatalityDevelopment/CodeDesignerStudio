// Game artwork (box covers) for the workbench: fetched once from where a console pack says covers are kept (the PS2
// pack: the community ps2-covers repository, by disc serial) and cached in the user data folder, so a cover seen once
// shows offline and is not fetched again.
//
//   GET /api/art?url=<https URL>   the image (cached); 404 when the source has none
//
// Only https URLs on public hosts are fetched, only images are kept, and at most MAX_BYTES of each. A miss is
// remembered for a day, so a game without a cover does not ask again on every look.

import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';
import { mkdir, readFile, stat, writeFile } from 'node:fs/promises';
import type { IncomingMessage, ServerResponse } from 'node:http';
import { isIP } from 'node:net';
import { join } from 'node:path';
import { userDataDir } from './files.ts';

const MAX_BYTES = 8 << 20;
const MISS_MS = 24 * 3600_000;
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
  const res = await fetch(url, { redirect: 'follow', headers: { 'User-Agent': 'CodeDesignerStudio' }, signal: AbortSignal.timeout(20_000) });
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

export async function handleArtRoutes(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  if (url.pathname !== '/api/art' || req.method !== 'GET') { return false; }
  const target = fetchable(url.searchParams.get('url') ?? '');
  if (!target) { res.writeHead(400, { 'Content-Type': 'text/plain' }).end('An https URL on a public host.'); return true; }
  const key = keyOf(target.href);
  try {
    let image = await cached(key);
    if (!image && !(await missedRecently(key))) { image = await download(target, key); }
    if (!image) { res.writeHead(404, { 'Cache-Control': 'no-store' }).end(); return true; }
    res.writeHead(200, { 'Content-Type': image.type, 'Cache-Control': 'private, max-age=604800' }).end(await readFile(image.path));
  } catch {
    // Offline, or the source is down: no picture this time.
    res.writeHead(404, { 'Cache-Control': 'no-store' }).end();
  }
  return true;
}
