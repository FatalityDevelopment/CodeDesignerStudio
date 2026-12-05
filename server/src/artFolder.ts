// Box covers from a folder of your own: image files named by game title, as No-Intro names its games ("Mario Kart DS
// (USA) (En,Fr,De,Es,It).jpg", or with the punctuation written as dashes, "Mario-Kart-DS--USA---En-Fr-De-Es-It-.jpg"),
// or by serial ("SCUS-97275.png", a DS game code "AMCE.jpg").
//
//   GET /api/art/folder?folder=<absolute path>&serial=&title=&file=   the best image in the folder for the game; 404
//                                                                     when none matches
//
// A game is matched by its ROM file's name first (`file`, named as No-Intro names it), then its serial, then its
// title; a title may be a cartridge header's, cut short and in capitals ("MARIOKART DS"), so a title that only starts
// one game's name in the folder matches that game. Among a game's regions, the one its file names comes first, then
// the one its serial says (a DS game code's last letter: E USA, P Europe, J Japan), then USA, Europe, World. Only
// image files are served.

import { readdir, readFile, stat } from 'node:fs/promises';
import type { ServerResponse } from 'node:http';
import { extname, isAbsolute, join } from 'node:path';

const TYPES: Record<string, string> = { '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.png': 'image/png', '.webp': 'image/webp', '.gif': 'image/gif' };

const REGIONS = ['USA', 'Europe', 'Japan', 'World', 'Australia', 'Korea', 'Asia', 'Canada', 'Brazil', 'France', 'Germany',
  'Spain', 'Italy', 'UK', 'Netherlands', 'Sweden', 'Scandinavia', 'Denmark', 'Norway', 'Finland', 'Russia', 'China',
  'Taiwan', 'Hong-Kong', 'Greece', 'Poland', 'Portugal', 'Belgium', 'Switzerland', 'Austria', 'Unknown'];
const REGION_TAG = new RegExp(`--(${REGIONS.join('|')})(?=-|$)`, 'i');

/** Letters and digits, lower-case, accents taken off. */
function alnum(s: string): string {
  return s.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
}

/**
 * A game name's title key and first region: "Mario Kart DS (USA) (En,Fr)" and "Mario-Kart-DS--USA---En-Fr-" are both
 * {key: "mariokartds", region: "usa"}. A name without a region tag is all title.
 */
export function nameKey(name: string): { key: string; region: string } {
  const dashed = name.replace(/\.[A-Za-z0-9]{2,4}$/, '').replace(/[^\p{L}\p{N}]/gu, '-');
  const tag = REGION_TAG.exec(dashed);
  return { key: alnum(tag ? dashed.slice(0, tag.index) : dashed), region: tag ? tag[1].toLowerCase() : '' };
}

export interface ArtFile { file: string; key: string; region: string; serial: string }

/** The images of a folder (file names), keyed. */
export function indexArt(files: string[]): ArtFile[] {
  return files.filter(f => TYPES[extname(f).toLowerCase()]).map(file => {
    const { key, region } = nameKey(file);
    return { file, key, region, serial: alnum(file.replace(/\.[A-Za-z0-9]{2,4}$/, '')) };
  });
}

/** Regions best first for a serial: a DS/GBA game code's last letter names its region. */
function regionOrder(serial: string): string[] {
  const code = /^[A-Z0-9]{3}([A-Z])$/.exec(serial.trim().toUpperCase())?.[1];
  const own = ({ E: 'usa', P: 'europe', J: 'japan', K: 'korea', U: 'australia', D: 'germany', F: 'france', S: 'spain', I: 'italy' } as Record<string, string>)[code ?? ''];
  return [...(own ? [own] : []), 'usa', 'europe', 'world', 'japan'];
}

function best(files: ArtFile[], serial: string, region = ''): ArtFile | undefined {
  const order = [...(region ? [region] : []), ...regionOrder(serial)];
  const rank = (f: ArtFile) => { const i = order.indexOf(f.region); return i < 0 ? order.length : i; };
  // Same region: the plainest name (no "[b]" bad-dump or other extra tags) first.
  return [...files].sort((a, b) => rank(a) - rank(b) || a.file.length - b.file.length || a.file.localeCompare(b.file))[0];
}

/** The image in `art` for a game, by its ROM file's name, serial or title; undefined when none matches. */
export function matchArt(art: ArtFile[], game: { file?: string; serial?: string; title?: string }): string | undefined {
  const serial = game.serial ?? '';
  const exact = (key: string, region = '') => key ? best(art.filter(a => a.key === key), serial, region) : undefined;
  const fileName = game.file?.split(/[\\/]/).pop() ?? '';
  const named = nameKey(fileName);
  const byFile = fileName ? exact(named.key, named.region) : undefined;
  if (byFile) { return byFile.file; }
  const s = alnum(serial);
  const bySerial = s.length >= 4 ? art.find(a => a.serial === s) : undefined;
  if (bySerial) { return bySerial.file; }
  const title = alnum(game.title ?? '');
  const byTitle = exact(title);
  if (byTitle) { return byTitle.file; }
  // A header title cut short: the one game whose name it starts.
  if (title.length >= 6) {
    const starting = art.filter(a => a.key.startsWith(title));
    if (starting.length && starting.every(a => a.key === starting[0].key)) { return best(starting, serial)?.file; }
  }
  return undefined;
}

// Folders read before, kept until the folder changes.
const indexes = new Map<string, { mtimeMs: number; art: ArtFile[] }>();

async function folderArt(folder: string): Promise<ArtFile[]> {
  const { mtimeMs } = await stat(folder);
  const known = indexes.get(folder);
  if (known && known.mtimeMs === mtimeMs) { return known.art; }
  const entries = await readdir(folder, { withFileTypes: true });
  const art = indexArt(entries.filter(e => e.isFile()).map(e => e.name));
  indexes.set(folder, { mtimeMs, art });
  return art;
}

export async function handleArtFolder(res: ServerResponse, url: URL): Promise<void> {
  const folder = url.searchParams.get('folder') ?? '';
  if (!isAbsolute(folder)) { res.writeHead(400, { 'Content-Type': 'text/plain' }).end('An absolute folder path.'); return; }
  try {
    const file = matchArt(await folderArt(folder), {
      file: url.searchParams.get('file') ?? undefined, serial: url.searchParams.get('serial') ?? undefined, title: url.searchParams.get('title') ?? undefined,
    });
    if (!file) { res.writeHead(404, { 'Cache-Control': 'no-store' }).end(); return; }
    res.writeHead(200, { 'Content-Type': TYPES[extname(file).toLowerCase()], 'Cache-Control': 'private, max-age=300' }).end(await readFile(join(folder, file)));
  } catch {
    // No such folder, or it cannot be read.
    res.writeHead(404, { 'Cache-Control': 'no-store' }).end();
  }
}
