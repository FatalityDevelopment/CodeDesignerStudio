// Cheat code formats, contributed by console packs. A format converts its device's codes either straight to another
// format of its console (`convert`, when a pack converts device to device, as the PS2's does) or through the
// console's raw form (`toRaw` / `fromRaw`). Titles and descriptions between the codes are kept. Formats can ask for
// options (an AR MAX game id, a GameShark key).

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';

export interface CheatOption {
  id: string;
  label: string;
  kind: 'hex' | 'number' | 'select' | 'boolean';
  default: number | boolean;
  /** For select: value and label. */
  choices?: Array<{ value: number; label: string }>;
  help?: string;
}

export type CheatOptionValues = Record<string, number | boolean>;

export interface CheatFormat {
  /** Unique, by convention "<console>.<format>": "ps2.cb7". */
  id: string;
  /** The console id it is for. */
  console: string;
  name: string;
  description?: string;
  /** The raw format itself (converting to or from it changes nothing). */
  raw?: boolean;
  /** Converts this format's text to another format of the same console that also has `convert`. */
  convert?: (text: string, toId: string, options: CheatOptionValues) => string;
  /** This format's code list as raw codes. Throws when the text cannot be read. */
  toRaw?: (text: string) => string;
  /** Raw codes in this format. */
  fromRaw?: (text: string) => string;
  /** How sure it is that the text is in this format, 0 to 1 (for Auto-detect). */
  detect?: (text: string) => number;
  /** Settings this format needs when it is read or written. */
  options?: CheatOption[];
  /**
   * Codes that write `bytes` at `address` of memory space `space` (for a raw format: Memory Diff's Copy as Codes);
   * undefined when codes cannot write there.
   */
  write?: (space: string, address: number, bytes: Uint8Array) => string[] | undefined;
}

const formats = signal<CheatFormat[]>([]);

export function registerCheatFormat(format: CheatFormat): Disposable {
  formats.update(list => [...list.filter(f => f.id !== format.id), format]);
  return toDisposable(() => formats.update(list => list.filter(f => f !== format)));
}

/** The formats of a console (or every format), the raw one first, in the order registered. Reactive. */
export function cheatFormats(consoleId?: string): CheatFormat[] {
  return formats().filter(f => !consoleId || f.console === consoleId)
    .sort((a, b) => Number(!!b.raw) - Number(!!a.raw));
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

/** The options two formats need, each once, with their defaults. */
export function cheatOptions(...list: Array<CheatFormat | undefined>): CheatOption[] {
  const seen = new Map<string, CheatOption>();
  for (const f of list) { for (const o of f?.options ?? []) { if (!seen.has(o.id)) { seen.set(o.id, o); } } }
  return [...seen.values()];
}

/** Converts a code list between two formats of a console: directly when both can, else through raw. */
export function convertCheats(text: string, from: CheatFormat, to: CheatFormat, options: CheatOptionValues = {}): string {
  if (from.console !== to.console) { throw new Error(`${from.name} is for ${from.console}, ${to.name} for ${to.console}.`); }
  const values = Object.fromEntries(cheatOptions(from, to).map(o => [o.id, options[o.id] ?? o.default]));
  if (from.convert && to.convert) { return from.convert(text, to.id, values); }
  const raw = from.raw ? text : from.toRaw ? from.toRaw(text) : undefined;
  if (raw === undefined) { throw new Error(`${from.name} cannot be read as raw codes.`); }
  if (to.raw) { return raw; }
  if (!to.fromRaw) { throw new Error(`${to.name} cannot be written from raw codes.`); }
  return to.fromRaw(raw);
}

/** Codes writing `bytes` at `address` of `space` in the console's raw format, or undefined when it has none for it. */
export function writeCodes(consoleId: string, space: string, address: number, bytes: Uint8Array): string[] | undefined {
  for (const f of formats()) {
    if (f.console !== consoleId || !f.write) { continue; }
    const codes = f.write(space, address, bytes);
    if (codes) { return codes; }
  }
  return undefined;
}
