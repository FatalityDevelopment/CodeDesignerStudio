// Cheat code formats, contributed by console packs: each converts its device's codes to and from the console's raw
// (unencrypted) form, so any two formats of a console convert through raw. Titles and descriptions between the
// codes are kept.

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';

export interface CheatFormat {
  /** Unique, by convention "<console>.<format>": "ps2.cb7". */
  id: string;
  /** The console id it is for. */
  console: string;
  name: string;
  description?: string;
  /** The raw format itself (converting to or from it changes nothing). */
  raw?: boolean;
  /** This format's code list as raw codes. Throws when the text cannot be read. */
  toRaw: (text: string) => string;
  /** Raw codes in this format. */
  fromRaw: (text: string) => string;
  /** How sure it is that the text is in this format, 0 to 1 (for Auto-detect). */
  detect?: (text: string) => number;
}

const formats = signal<CheatFormat[]>([]);

export function registerCheatFormat(format: CheatFormat): Disposable {
  formats.update(list => [...list.filter(f => f.id !== format.id), format]);
  return toDisposable(() => formats.update(list => list.filter(f => f !== format)));
}

/** The formats of a console (or every format), the raw one first. Reactive. */
export function cheatFormats(consoleId?: string): CheatFormat[] {
  return formats().filter(f => !consoleId || f.console === consoleId)
    .sort((a, b) => Number(!!b.raw) - Number(!!a.raw) || a.name.localeCompare(b.name));
}

/** The format the text most likely is in, among a console's formats. */
export function detectCheatFormat(text: string, consoleId: string): CheatFormat | undefined {
  let best: { f: CheatFormat; score: number } | undefined;
  for (const f of cheatFormats(consoleId)) {
    const score = f.detect?.(text) ?? 0;
    if (score > 0 && (!best || score > best.score)) { best = { f, score }; }
  }
  return best?.f;
}

/** Converts a code list between two formats of a console, through raw. */
export function convertCheats(text: string, from: CheatFormat, to: CheatFormat): string {
  if (from.console !== to.console) { throw new Error(`${from.name} is for ${from.console}, ${to.name} for ${to.console}.`); }
  const raw = from.raw ? text : from.toRaw(text);
  return to.raw ? raw : to.fromRaw(raw);
}
