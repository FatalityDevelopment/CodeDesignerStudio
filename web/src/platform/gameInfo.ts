// What Studio knows about a console's games, from its pack: titles and regions by serial (the pack's game list) and
// box covers (the pack's cover source, fetched and cached by the server's /api/art). Everything that shows a game
// (Run and Debug, the cheat archive, the compatibility page) asks here.

import { signal } from '../base/signals';
import { consoleInfo } from './consoles';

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

/** Where the cover of a game loads from (through the server's cache), when its console's pack has covers. */
export function coverUrl(consoleId: string, serial: string | undefined): string | undefined {
  const template = consoleInfo(consoleId)?.covers;
  if (!template || !serial) { return undefined; }
  const url = template.replace('{serial}', encodeURIComponent(normalizeSerial(serial)));
  return `/api/art?${new URLSearchParams({ url })}`;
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
