// What Studio knows about a console's games, from its pack: titles and regions by serial (the pack's game list) and
// box covers (a folder of your own through the server's /api/art/folder, PX86's game database through its
// /api/art/gamedb, then the pack's cover source through its /api/art; the server fetches and caches the last two).
// Everything that shows a game (Run and Debug, the cheat archive, the compatibility page) asks here.

import { signal } from '../base/signals';
import { getSetting } from './configuration';
import { consoleInfo } from './consoles';

/** Folders of your own box covers, per console: [{console: "nds", folder: "F:\Games\Art\NDS"}]. */
export const ARTWORK_FOLDERS_SETTING = 'console.artworkFolders';

export interface GameEntry {
  serial: string;
  title: string;
  region?: string;
}

/**
 * A disc serial as cover sources and game lists write it: "SLUS_216.93", "slus-21693" and "SLUS21693" are all
 * "SLUS-21693". Anything not shaped like letters then digits is returned trimmed and upper-cased.
 */
export function normalizeSerial(serial: string): string {
  const s = serial.trim().toUpperCase();
  const m = /^([A-Z]{3,5})[-_ ]?(\d{3})[.]?(\d{2,3})$/.exec(s);
  return m ? `${m[1]}-${m[2]}${m[3]}` : s;
}

/** A serial found in text ("007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt"), normalized. */
export function serialIn(text: string): string | undefined {
  const m = /\b([A-Z]{4})[-_ ](\d{3})[.]?(\d{2})\b/.exec(text.toUpperCase());
  return m ? `${m[1]}-${m[2]}${m[3]}` : undefined;
}

/** Your artwork folders for a console (the console.artworkFolders rows naming it), in order. Reactive. */
export function artworkFolders(consoleId: string): string[] {
  const rows = getSetting<unknown>(ARTWORK_FOLDERS_SETTING);
  if (!Array.isArray(rows)) { return []; }
  return rows.filter((r): r is { console: string; folder: string } => typeof r?.console === 'string' && typeof r?.folder === 'string')
    .filter(r => r.console.trim().toLowerCase() === consoleId.toLowerCase() && r.folder.trim()).map(r => r.folder.trim());
}

/**
 * Where the cover of a game may load from, best first: your artwork folders for the console (matched by the game's
 * file name, serial or title), PX86's game database when the console's pack names the console there, then the pack's
 * cover source. The title goes to the database too: it knows some consoles' games (Nintendo's) by name rather than
 * serial. Empty when there is none of them, or nothing to know the game by.
 */
export function coverUrls(consoleId: string, serial: string | undefined, title?: string, file?: string): string[] {
  const info = consoleInfo(consoleId);
  const s = serial?.trim() ? normalizeSerial(serial) : '';
  const t = title?.trim() ?? '';
  const f = file?.trim() ?? '';
  const urls: string[] = [];
  if (s || t || f) {
    for (const folder of artworkFolders(consoleId)) {
      urls.push(`/api/art/folder?${new URLSearchParams({ folder, ...(s ? { serial: s } : {}), ...(t ? { title: t } : {}), ...(f ? { file: f } : {}) })}`);
    }
  }
  if (!info || !s) { return urls; }
  if (info.gameDb) { urls.push(`/api/art/gamedb?${new URLSearchParams({ console: info.gameDb, serial: s, ...(t ? { title: t } : {}) })}`); }
  if (info.covers) {
    // With a cover index, the serial of the cover to fetch (none when the source has no cover of the game).
    const cover = info.coverIndex ? coverSerialIn(coverIndex(consoleId), s) : s;
    if (cover) { urls.push(`/api/art?${new URLSearchParams({ url: coverUrl(info.covers, cover) })}`); }
  }
  return urls;
}

/** A cover source's URL for `serial`: {serial} is the serial, {serial:N} its first N characters. */
export function coverUrl(template: string, serial: string): string {
  return template.replace(/\{serial(?::(\d+))?\}/g, (_, n?: string) => encodeURIComponent(n ? serial.slice(0, Number(n)) : serial));
}

/**
 * The serials a cover source has pictures for, and how many of a serial's first characters name its game (the rest
 * are its release: version, region). A pack names one when its source keeps covers by release (Xbox discs by XMID).
 */
export interface CoverIndex { game: number; serials: string[] }

/**
 * The serial of the cover to show for `serial` from a source with `index`: its own when the source has it, else
 * another release of the same game, one for the same region (the serial's last character) first. Undefined when the
 * source has none of the game, or while the index loads.
 */
export function coverSerialIn(index: CoverIndex | undefined, serial: string): string | undefined {
  if (!index) { return undefined; }
  if (index.serials.includes(serial)) { return serial; }
  const game = serial.slice(0, index.game);
  const releases = index.serials.filter(s => s.slice(0, index.game) === game);
  return releases.find(s => s.at(-1) === serial.at(-1)) ?? releases[0];
}

const coverIndexes = signal<Record<string, CoverIndex | 'loading' | 'none'>>({});

/** A console's cover index, loading it the first time (undefined until loaded, or when it has none). Reactive. */
export function coverIndex(consoleId: string): CoverIndex | undefined {
  const state = coverIndexes()[consoleId];
  if (state === undefined) { void loadCoverIndex(consoleId); return undefined; }
  return typeof state === 'object' ? state : undefined;
}

async function loadCoverIndex(consoleId: string): Promise<void> {
  const url = consoleInfo(consoleId)?.coverIndex;
  if (!url) { return; }
  coverIndexes.update(c => ({ ...c, [consoleId]: 'loading' }));
  try {
    const data = await (await fetch(url)).json() as Partial<CoverIndex>;
    const index = { game: Number(data.game) || 0, serials: (data.serials ?? []).map(String) };
    coverIndexes.update(c => ({ ...c, [consoleId]: index }));
  } catch {
    coverIndexes.update(c => ({ ...c, [consoleId]: 'none' }));
  }
}

const lists = signal<Record<string, GameEntry[] | 'loading' | 'none'>>({});
const indexes = new Map<string, Map<string, GameEntry>>();

/** A console's games, loading them the first time (undefined until loaded, [] when its pack has no list). Reactive. */
export function gameList(consoleId: string): GameEntry[] | undefined {
  const state = lists()[consoleId];
  if (state === undefined) { void load(consoleId); return undefined; }
  if (state === 'loading') { return undefined; }
  return state === 'none' ? [] : state;
}

async function load(consoleId: string): Promise<void> {
  const url = consoleInfo(consoleId)?.gameList;
  if (!url) { return; } // the pack may register later; ask again then
  lists.update(l => ({ ...l, [consoleId]: 'loading' }));
  try {
    const data = await (await fetch(url)).json() as { fields?: string[]; games?: unknown[][] };
    const fields = data.fields ?? ['serial', 'title', 'region'];
    const at = (name: string) => fields.indexOf(name);
    const games = (data.games ?? []).map(row => ({
      serial: String(row[at('serial')] ?? ''), title: String(row[at('title')] ?? ''), region: at('region') >= 0 ? String(row[at('region')] ?? '') || undefined : undefined,
    })).filter(g => g.serial && g.title);
    indexes.set(consoleId, new Map(games.map(g => [normalizeSerial(g.serial), g])));
    lists.update(l => ({ ...l, [consoleId]: games }));
  } catch {
    lists.update(l => ({ ...l, [consoleId]: 'none' }));
  }
}

/** A game by serial, from its console's list (undefined until the list loads, or when it is not there). Reactive. */
export function gameBySerial(consoleId: string, serial: string | undefined): GameEntry | undefined {
  if (!serial || !gameList(consoleId)) { return undefined; }
  return indexes.get(consoleId)?.get(normalizeSerial(serial));
}
