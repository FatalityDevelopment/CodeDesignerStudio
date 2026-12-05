// The cheat manager's model, as Code Designer's Cheat List: a game's cheat lists, each cheat a name, a section, on or
// off, and its source (raw codes and Code Designer Script, mixed: a raw `AAAAAAAA VVVVVVVV` line is CDS too), with
// notes. Lists are JSON files (`cheats/<serial>/<list>.json` beside the console workspace) so they can be edited by
// hand or by an assistant.

export interface Cheat {
  name: string;
  section?: string;
  enabled: boolean;
  /** Raw codes and CDS. */
  source: string;
  notes?: string;
}

export interface CheatList {
  title: string;
  /** The game's serial. */
  game?: string;
  cheats: Cheat[];
}

const text = (v: unknown) => (typeof v === 'string' ? v : '');

/** A list from its file's text; a cheat without a name or source is kept with defaults. */
export function parseCheatList(json: string, fallbackTitle: string): CheatList {
  const data = JSON.parse(json) as Record<string, unknown>;
  const cheats = (Array.isArray(data.cheats) ? data.cheats : []).filter((c): c is Record<string, unknown> => !!c && typeof c === 'object')
    .map(c => {
      const cheat: Cheat = { name: text(c.name), enabled: c.enabled !== false, source: text(c.source) };
      if (text(c.section)) { cheat.section = text(c.section); }
      if (text(c.notes)) { cheat.notes = text(c.notes); }
      return cheat;
    });
  return { title: text(data.title) || fallbackTitle, game: text(data.game) || undefined, cheats };
}

/** A list as its file holds it (2-space JSON, empty fields left out). */
export function serializeCheatList(list: CheatList): string {
  const cheats = list.cheats.map(c => ({
    name: c.name, ...(c.section ? { section: c.section } : {}), enabled: c.enabled, source: c.source, ...(c.notes ? { notes: c.notes } : {}),
  }));
  return `${JSON.stringify({ title: list.title, ...(list.game ? { game: list.game } : {}), cheats }, null, 2)}\n`;
}

const RAW = /^\s*[0-9a-f]{8}\s+[0-9a-f]{8}\s*$/i;

/** Pasted text as cheats: each `#Name`, `[Name]` or plain name line starts a cheat, the code lines under it are its
 *  source. Lines before any name become one cheat named "Pasted". */
export function parsePasted(pasted: string): Cheat[] {
  const cheats: Cheat[] = [];
  let current: Cheat | null = null;
  for (const raw of pasted.replace(/\r\n?/g, '\n').split('\n')) {
    const line = raw.trim();
    if (!line) { continue; }
    const bracket = /^\[(.+)\]$/.exec(line);
    const hash = /^#\s*(.+)$/.exec(line);
    const isName = bracket || hash || !RAW.test(line);
    if (isName) {
      current = { name: (bracket?.[1] ?? hash?.[1] ?? line).trim(), enabled: true, source: '' };
      cheats.push(current);
      continue;
    }
    if (!current) { current = { name: 'Pasted', enabled: true, source: '' }; cheats.push(current); }
    current.source += `${current.source ? '\n' : ''}${line.toUpperCase().replace(/\s+/, ' ')}`;
  }
  return cheats.filter(c => c.source);
}

/** A raw code as numbers. */
export interface Code { code: number; value: number }

export function parseCodeText(hex: { code: string; value: string }): Code {
  return { code: parseInt(hex.code, 16) >>> 0, value: parseInt(hex.value, 16) >>> 0 };
}

export function codeText(c: Code): string {
  return `${c.code.toString(16).toUpperCase().padStart(8, '0')} ${c.value.toString(16).toUpperCase().padStart(8, '0')}`;
}

/** Codes as memory writes, for sending once: 0/1/2 codes are byte, half and word writes to EE RAM. The others
 *  (increments, conditionals, timers, serial writes) only make sense applied every frame, so they are counted, not
 *  written. */
export function onceWrites(codes: ReadonlyArray<Code>, addressMask = 0x01ff_ffff): { writes: Array<{ address: number; bytes: Uint8Array }>; engineOnly: number } {
  const writes: Array<{ address: number; bytes: Uint8Array }> = [];
  let engineOnly = 0;
  for (const { code, value } of codes) {
    const kind = code >>> 28;
    const address = (code & addressMask) >>> 0;
    const size = kind === 0 ? 1 : kind === 1 ? 2 : kind === 2 ? 4 : 0;
    if (!size) { engineOnly++; continue; }
    const bytes = new Uint8Array(size);
    for (let k = 0; k < size; k++) { bytes[k] = (value >>> (8 * k)) & 0xff; }
    const last = writes[writes.length - 1];
    if (last && last.address + last.bytes.length === address) {
      const joined = new Uint8Array(last.bytes.length + size);
      joined.set(last.bytes);
      joined.set(bytes, last.bytes.length);
      last.bytes = joined;
    } else {
      writes.push({ address, bytes });
    }
  }
  return { writes, engineOnly };
}

/** Codes as a .bin of raw pairs: code then value, each a little-endian word. */
export function codesBinary(codes: ReadonlyArray<Code>): Uint8Array {
  const out = new Uint8Array(codes.length * 8);
  const view = new DataView(out.buffer);
  codes.forEach((c, k) => { view.setUint32(k * 8, c.code, true); view.setUint32(k * 8 + 4, c.value, true); });
  return out;
}

/** The name a list's codes are applied under by the emulator's cheat engine. */
export function engineName(list: Pick<CheatList, 'title'>): string {
  return `list: ${list.title}`;
}

/** `3 codes`, `1 code`. */
export function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`;
}
