// Names for IOP module code, at the addresses a game loaded each module to. Every IRX carries tables loadcore links
// by: an export table for each library it provides (function pointers by index) and an import table for each library
// it calls (a two-instruction stub per function, the index in the second). Indices are the same in every game, so
// knowledge/iop-exports.json (from PCSX2 and ps2sdk) names them: exports where the function is, imports at the stub
// the module calls. Revives Code Designer's IopModuleLabelizer, which found only tables still holding their magic.
//
// Registering a library overwrites its export table's magic: the table becomes ps2sdk's iop_library_t, { prev,
// caller, version, flags, name[8], exports[] }, chained through `prev` to the library registered before it. So
// export tables are found by that shape and kept only when their chain holds (each `prev` another table, or 0), and
// `caller`, when set, points at an import table. Import tables keep their magic.

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import type { Label } from '../../../web/src/contrib/console/labels';

/** knowledge/iop-exports.json: export names by library and index. */
export interface IopExportNames {
  format: number;
  source?: string;
  /** Names every library's index has (0 start, 2 shutdown). */
  common: Record<string, string>;
  modules: Record<string, Record<string, string>>;
}

/** A loaded module's code, for the scan: its name and where its text is, and its Modules.List id when it has one. */
export interface ModuleText { name: string; start: number; length: number; id?: string }

const EXPORT_MAGIC = 0x41c0_0000;
const IMPORT_MAGIC = 0x41e0_0000;
/** magic (or prev), link (or caller), version and flags, the library name. */
const HEADER = 20;
/** More entries than any library has: a bound for tables that are not what they seem. */
const MAX_ENTRIES = 512;
/** IOP RAM's size: addresses wrap at it, so labels name every mirror. */
export const IOP_RAM = 0x20_0000;
const JR_RA = 0x03e0_0008;

export const IOP_SPACE = 'iop-ram';

/** A function's name: from the list, the common indices, else "library_index". */
export function exportName(names: IopExportNames, library: string, index: number): string {
  return names.modules[library]?.[String(index)] ?? names.common[String(index)] ?? `${library}_${index}`;
}

const word = (ram: Uint8Array, at: number) =>
  at >= 0 && at + 4 <= ram.length ? (ram[at] | (ram[at + 1] << 8) | (ram[at + 2] << 16) | (ram[at + 3] << 24)) >>> 0 : 0;

/** An IOP address as an offset into IOP RAM, or undefined when it is not in RAM. */
const ramOffset = (address: number) => ((address & 0x1fff_ffff) < IOP_RAM ? address & (IOP_RAM - 1) : undefined);

/** The library name at a table's +12: 1 to 8 printable characters, zero-padded; undefined when it is not one. */
function libraryName(ram: Uint8Array, table: number): string | undefined {
  let name = '';
  for (let k = 0; k < 8; k++) {
    const c = ram[table + 12 + k];
    if (c === 0) { return name && ram.subarray(table + 12 + k, table + 20).every(b => b === 0) ? name : undefined; }
    if (c < 0x21 || c > 0x7e) { return undefined; }
    name += String.fromCharCode(c);
  }
  return name;
}

/** An export table's function pointers: word-aligned addresses in IOP RAM up to the zero that ends them. */
function exportsOf(ram: Uint8Array, table: number): number[] | undefined {
  const out: number[] = [];
  for (let k = table + HEADER; out.length < MAX_ENTRIES; k += 4) {
    const fn = word(ram, k);
    if (fn === 0) { return out.length ? out : undefined; }
    const at = ramOffset(fn);
    if (at === undefined || at & 3) { return undefined; }
    out.push(at);
  }
  return undefined;
}

/** Word-aligned offsets of a module's text that can start a table. */
function* tableStarts(ram: Uint8Array, text: ModuleText): Generator<number> {
  const end = Math.min(ram.length, text.start + text.length);
  for (let at = (text.start + 3) & ~3; at + HEADER <= end; at += 4) { yield at; }
}

/**
 * Every export table in the modules' code, registered or not: by magic, or by shape with its chain checked
 * (each `prev` must be 0 or another table found, `caller` 0 or an import table).
 */
export function exportTables(ram: Uint8Array, texts: ModuleText[]): Map<number, { library: string; exports: number[] }> {
  const found = new Map<number, { library: string; exports: number[]; prev?: number }>();
  for (const text of texts) {
    for (const at of tableStarts(ram, text)) {
      const magic = word(ram, at);
      const registered = magic !== EXPORT_MAGIC;
      if (registered) {
        if (magic !== 0 && (ramOffset(magic) === undefined || magic & 3)) { continue; }
        const caller = word(ram, at + 4);
        if (caller !== 0 && word(ram, ramOffset(caller) ?? -1) !== IMPORT_MAGIC) { continue; }
      }
      const library = libraryName(ram, at);
      const exports = library ? exportsOf(ram, at) : undefined;
      if (!library || !exports) { continue; }
      found.set(at, { library, exports, prev: registered && magic ? ramOffset(magic) : undefined });
    }
  }
  // Drop tables whose chain leads nowhere, until none do.
  for (let changed = true; changed;) {
    changed = false;
    for (const [at, t] of found) {
      if (t.prev !== undefined && !found.has(t.prev)) { found.delete(at); changed = true; }
    }
  }
  return new Map([...found].map(([at, t]) => [at, { library: t.library, exports: t.exports }]));
}

/** The labels the modules' code gives: exports at their functions, imports at their stubs. */
export function scanIopRam(ram: Uint8Array, texts: ModuleText[], names: IopExportNames): Label[] {
  const labels: Label[] = [];
  const holder = (at: number) => texts.find(t => at >= t.start && at < t.start + t.length);
  const owner = (at: number) => holder(at)?.name ?? 'IOP RAM';
  for (const [at, table] of exportTables(ram, texts)) {
    // Libraries point unused indices at one placeholder: one label there, named by its first index.
    const indices = new Map<number, number[]>();
    table.exports.forEach((fn, index) => indices.set(fn, [...indices.get(fn) ?? [], index]));
    for (const [fn, list] of indices) {
      labels.push({
        space: IOP_SPACE, address: fn, name: exportName(names, table.library, list[0]), kind: 'function',
        detail: `${table.library} export${list.length > 1 ? 's' : ''} ${list.join(', ')} (in ${owner(at)})`,
        module: holder(fn)?.id,
      });
    }
  }
  for (const text of texts) {
    for (const at of tableStarts(ram, text)) {
      if (word(ram, at) !== IMPORT_MAGIC) { continue; }
      const library = libraryName(ram, at);
      if (!library) { continue; }
      for (let k = at + HEADER, n = 0; n < MAX_ENTRIES; k += 8, n++) {
        const jump = word(ram, k);
        const delay = word(ram, k + 4);
        // Before linking the stub returns (jr ra); after, it jumps to the export. The delay slot holds the index.
        if ((jump !== JR_RA && jump >>> 26 !== 2) || delay >>> 16 !== 0x2400) { break; }
        const index = delay & 0xffff;
        labels.push({
          space: IOP_SPACE, address: k, name: exportName(names, library, index), kind: 'function', size: 8,
          detail: `${text.name} import of ${library} ${index}`, module: text.id,
        });
      }
    }
  }
  return labels;
}

/**
 * Keeps the "IOP modules" label set in line with the loaded modules: IOP RAM is read and scanned when they change.
 * Each label names its module, so Studio keeps a module's labels after it unloads (trace records from before an IOP
 * reboot are named from the code that ran).
 */
export async function followIopModules(api: PackApi): Promise<void> {
  const names = await (await fetch(api.pack.url('knowledge/iop-exports.json'))).json() as IopExportNames;
  const set = api.labels.createSet('ps2.iop-modules', 'modules', 'IOP modules');
  let generation = 0;

  api.effect(() => {
    const texts: ModuleText[] = api.target.modules().filter(m => m.cpu === 'iop').flatMap(m => {
      const text = m.sections.find(s => s.name === 'text');
      return text && text.range.length
        ? [{ name: m.name, start: text.range.address & (IOP_RAM - 1), length: text.range.length, id: m.id }]
        : [];
    });
    const mine = ++generation;
    if (!texts.length) { set.update([]); return; }
    void (async () => {
      try {
        const reply = await api.target.call<{ data: string }>('Memory', 'Read', { range: { space: IOP_SPACE, address: 0, length: IOP_RAM } });
        if (mine !== generation) { return; } // the list changed while reading: the newer pass labels
        // The emulator ran on while RAM was read: labels are kept per module, so make sure these modules still
        // held it (during boot they come and go faster than the list is followed).
        const now = await api.target.call<{ modules: Array<{ id: string }> }>('Modules', 'List', {});
        const ids = new Set(now.modules.map(m => m.id));
        if (mine !== generation || texts.some(t => t.id && !ids.has(t.id))) { return; }
        const raw = atob(reply.data);
        const ram = new Uint8Array(raw.length);
        for (let i = 0; i < raw.length; i++) { ram[i] = raw.charCodeAt(i); }
        set.update(scanIopRam(ram, texts, names));
      } catch { /* the next module change tries again */ }
    })();
  });
}
