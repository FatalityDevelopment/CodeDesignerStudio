// Where a memory card's saves come from: a card image (.ps2, read whole and written back after each change) or a
// folder card as PCSX2 keeps them (a folder, usually named like Mcd001.ps2, holding each save as a folder of files).
//
// A folder card's own files start with _pcsx2_: _pcsx2_superblock (the card's first page), and in a save's folder
// _pcsx2_index (YAML: the folder's times under $ROOT, each file's order and times under its name),
// _pcsx2_meta_directory (the save's 512-byte directory entry, when it is not the usual one) and _pcsx2_meta/<file>
// (a file's entry). Everything else is the saves' own files, as they are on the card.

import {
  MemoryCard, MemoryCardError, parseEntry, readPsu, writePsu, type PsuSave, type Save, type SaveFile,
} from './memcard';

export interface CardSource {
  readonly kind: 'image' | 'folder';
  saves(): Save[];
  readFile(save: string, file: string): Uint8Array;
  space(): { total: number; free: number };
  /** Extra facts for the header ("no ECC"). */
  notes(): string[];
  exportPsu(save: string): Uint8Array;
  /** Copies a .psu's save onto the card (written through); returns its name. */
  importPsu(psu: Uint8Array, options?: { overwrite?: boolean }): Promise<string>;
  /** Copies a save read from any save file onto the card (written through); returns its name. */
  importSave(save: PsuSave, options?: { overwrite?: boolean }): Promise<string>;
  deleteSave(name: string): Promise<void>;
}

/** The file access a source needs (the pack API's files). */
export interface CardFiles {
  read(path: string): Promise<Uint8Array>;
  write(path: string, bytes: Uint8Array): Promise<unknown>;
  list(path: string): Promise<Array<{ name: string; path: string; type: 'file' | 'directory'; size: number; mtime: number }>>;
  mkdir(path: string): Promise<void>;
  delete(path: string): Promise<void>;
}

const CLUSTER = 1024;
const META_PREFIX = '_pcsx2_';

/** Clusters an 8 MB card has for saves, as the PS2 formats it (see MemoryCard.format). */
export function allocatableClusters(sizeMb = 8): number {
  const clustersPerCard = (sizeMb * 1024 * 1024) / CLUSTER;
  const fatClusters = Math.min(CLUSTER / 4, Math.ceil(clustersPerCard / (CLUSTER / 4)));
  const allocOffset = 8 + 1 + fatClusters;
  return ((clustersPerCard * 2) / 16 - 2) * 8 - allocOffset;
}

const join = (dir: string, name: string) => `${dir.replace(/[\\/]+$/, '')}${dir.includes('\\') ? '\\' : '/'}${name}`;

// ------------------------------------------------------------------ images

export class ImageCard implements CardSource {
  readonly kind = 'image';
  constructor(private readonly card: MemoryCard, private readonly path: string, private readonly files: Pick<CardFiles, 'write'>) {}
  saves() { return this.card.saves(); }
  readFile(save: string, file: string) { return this.card.readFile(save, file); }
  space() { return this.card.space(); }
  notes() { return this.card.hasEcc ? [] : ['no ECC']; }
  exportPsu(save: string) { return this.card.exportPsu(save); }
  importPsu(psu: Uint8Array, options?: { overwrite?: boolean }) { return this.importSave(readPsu(psu), options); }
  async importSave(save: PsuSave, options?: { overwrite?: boolean }) {
    const name = this.card.importSave(save, options);
    await this.files.write(this.path, this.card.image);
    return name;
  }
  async deleteSave(name: string) {
    this.card.deleteSave(name);
    await this.files.write(this.path, this.card.image);
  }
}

// ------------------------------------------------------------------ folders

interface IndexEntry { order?: number; created?: number; modified?: number }

/**
 * Reads a _pcsx2_index: a YAML mapping of names (and $ROOT, %ROOT in old cards) to {order, timeCreated,
 * timeModified}, in block or flow style. Only that shape is understood; anything else is ignored.
 */
export function parseIndex(text: string): Map<string, IndexEntry> {
  const out = new Map<string, IndexEntry>();
  const unquote = (s: string) => {
    s = s.trim();
    if (s.startsWith('"') && s.endsWith('"')) { return s.slice(1, -1).replace(/\\(.)/g, '$1'); }
    if (s.startsWith('\'') && s.endsWith('\'')) { return s.slice(1, -1).replace(/''/g, '\''); }
    return s;
  };
  const set = (entry: IndexEntry, key: string, value: string) => {
    const n = Number(value.trim());
    if (!Number.isFinite(n)) { return; }
    if (key === 'order') { entry.order = n; }
    if (key === 'timeCreated') { entry.created = n; }
    if (key === 'timeModified') { entry.modified = n; }
  };
  const name = (key: string) => (key === '%ROOT' ? '$ROOT' : key);
  // Flow style: {a: {order: 1, ...}, ...}, or a block mapping whose values are flows.
  const flow = /("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^\s{},:][^{},:]*?)\s*:\s*\{([^{}]*)\}/g;
  let m: RegExpExecArray | null;
  let any = false;
  while ((m = flow.exec(text))) {
    any = true;
    const entry: IndexEntry = {};
    for (const pair of m[2].split(',')) {
      const [k, v] = pair.split(':');
      if (v !== undefined) { set(entry, k.trim(), v); }
    }
    out.set(name(unquote(m[1])), entry);
  }
  if (any) { return out; }
  // Block style: a name at the left margin, then indented key: value lines.
  let current: IndexEntry | null = null;
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim() || line.trim().startsWith('#') || line.startsWith('---')) { continue; }
    const kv = /^(\s*)("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^:]+?)\s*:\s*(.*)$/.exec(line);
    if (!kv) { continue; }
    if (!kv[1]) {
      current = {};
      out.set(name(unquote(kv[2])), current);
    } else if (current) {
      set(current, kv[2].trim(), kv[3]);
    }
  }
  return out;
}

/**
 * PCSX2 keeps a card time in the index as its date fields read as UTC (timegm). The fields are Japan time (UTC+9),
 * so the moment is nine hours earlier than those seconds say.
 */
const JST = 9 * 3600_000;
export const fromIndexTime = (seconds: number) => new Date(seconds * 1000 - JST);
export const toIndexTime = (d: Date) => Math.floor((d.getTime() + JST) / 1000);

/** A _pcsx2_index for a save written here: its times, and each file's order and times. */
export function formatIndex(root: { created: Date; modified: Date }, files: Array<{ name: string; created: Date; modified: Date }>): string {
  const s = toIndexTime;
  const q = (k: string) => JSON.stringify(k);
  const lines = [`$ROOT:`, `  timeCreated: ${s(root.created)}`, `  timeModified: ${s(root.modified)}`];
  files.forEach((f, i) => lines.push(`${q(f.name)}:`, `  order: ${i + 1}`, `  timeCreated: ${s(f.created)}`, `  timeModified: ${s(f.modified)}`));
  return `${lines.join('\n')}\n`;
}

interface FolderSave extends Save { dir: string; data: Map<string, Uint8Array> }

export class FolderCard implements CardSource {
  readonly kind = 'folder';
  private constructor(private readonly root: string, private readonly files: CardFiles, private list: FolderSave[]) {}

  /** Reads a folder card: every save's files (a card holds at most 8 MB, so all of it is kept). */
  static async open(root: string, files: CardFiles): Promise<FolderCard> {
    const saves: FolderSave[] = [];
    for (const dir of await files.list(root)) {
      if (dir.type !== 'directory' || dir.name.startsWith(META_PREFIX)) { continue; }
      saves.push(await FolderCard.readSave(dir.path, dir.name, dir.mtime, files));
    }
    saves.sort((a, b) => a.name.localeCompare(b.name));
    return new FolderCard(root, files, saves);
  }

  private static async readSave(dir: string, name: string, mtime: number, files: CardFiles): Promise<FolderSave> {
    const entries = await files.list(dir);
    const tryRead = async (file: string) => {
      try { return await files.read(join(dir, file)); } catch { return undefined; }
    };
    const indexBytes = entries.some(e => e.name === '_pcsx2_index') ? await tryRead('_pcsx2_index') : undefined;
    const index = indexBytes ? parseIndex(new TextDecoder().decode(indexBytes)) : new Map<string, IndexEntry>();
    const metaDir = entries.some(e => e.name === '_pcsx2_meta_directory') ? await tryRead('_pcsx2_meta_directory') : undefined;
    const date = (seconds: number | undefined, fallback: number) => (seconds !== undefined ? fromIndexTime(seconds) : new Date(fallback));

    const own = entries.filter(e => e.type === 'file' && !e.name.startsWith(META_PREFIX));
    const data = new Map<string, Uint8Array>();
    const saveFiles: Array<SaveFile & { order: number }> = [];
    for (const e of own) {
      const bytes = await files.read(e.path);
      data.set(e.name.toLowerCase(), bytes);
      const ix = index.get(e.name);
      saveFiles.push({
        name: e.name, size: bytes.length, order: ix?.order ?? Number.MAX_SAFE_INTEGER,
        created: date(ix?.created, e.mtime), modified: date(ix?.modified, e.mtime),
      });
    }
    saveFiles.sort((a, b) => a.order - b.order || a.name.localeCompare(b.name));

    const rootIx = index.get('$ROOT');
    let created = date(rootIx?.created, mtime);
    let modified = date(rootIx?.modified, mtime);
    if (metaDir && metaDir.length >= 0x60) {
      const entry = parseEntry(metaDir.length >= 512 ? metaDir : Uint8Array.from({ length: 512 }, (_, i) => metaDir[i] ?? 0));
      if (entry.created.getTime()) { created = entry.created; }
      if (entry.modified.getTime()) { modified = entry.modified; }
    }
    const clusters = Math.ceil((saveFiles.length + 2) / 2) + saveFiles.reduce((n, f) => n + Math.ceil(f.size / CLUSTER), 0);
    return {
      name, dir, data, created, modified, sizeOnCard: clusters * CLUSTER,
      files: saveFiles.map(({ order: _order, ...f }) => f),
    };
  }

  saves(): Save[] { return this.list; }

  readFile(save: string, file: string): Uint8Array {
    const bytes = this.find(save).data.get(file.toLowerCase());
    if (!bytes) { throw new MemoryCardError(`${save} has no ${file}.`); }
    return bytes;
  }

  space() {
    const total = allocatableClusters() * CLUSTER;
    const used = this.list.reduce((n, s) => n + s.sizeOnCard, 0) + Math.ceil((this.list.length + 2) / 2) * CLUSTER;
    return { total, free: Math.max(0, total - used) };
  }

  notes() { return ['folder']; }

  exportPsu(save: string): Uint8Array {
    const s = this.find(save);
    return writePsu({
      name: s.name, created: s.created, modified: s.modified,
      files: s.files.map(f => ({ name: f.name, data: this.readFile(s.name, f.name), created: f.created, modified: f.modified })),
    });
  }

  importPsu(psu: Uint8Array, options: { overwrite?: boolean } = {}): Promise<string> {
    return this.importSave(readPsu(psu), options);
  }

  async importSave(save: PsuSave, options: { overwrite?: boolean } = {}): Promise<string> {
    if (!/^[^\\/:*?"<>|]+$/.test(save.name) || save.name.startsWith(META_PREFIX) || save.name === '.' || save.name === '..') {
      throw new MemoryCardError(`${save.name} cannot be a folder's name.`);
    }
    const existing = this.list.find(s => s.name.toLowerCase() === save.name.toLowerCase());
    if (existing && !options.overwrite) { throw new MemoryCardError(`${save.name} is already on this card.`); }
    const size = Math.ceil((save.files.length + 2) / 2) + save.files.reduce((n, f) => n + Math.ceil(f.data.length / CLUSTER), 0);
    if (size * CLUSTER > this.space().free + (existing?.sizeOnCard ?? 0)) {
      throw new MemoryCardError(`${save.name} needs ${size} KiB; the card has ${this.space().free / 1024} KiB free.`);
    }
    if (existing) { await this.files.delete(existing.dir); }
    const dir = join(this.root, save.name);
    await this.files.mkdir(dir);
    for (const f of save.files) { await this.files.write(join(dir, f.name), f.data); }
    await this.files.write(join(dir, '_pcsx2_index'), new TextEncoder().encode(formatIndex(save, save.files)));
    const now = Date.now();
    const read = await FolderCard.readSave(dir, save.name, now, this.files);
    this.list = [...this.list.filter(s => s !== existing), read].sort((a, b) => a.name.localeCompare(b.name));
    return save.name;
  }

  async deleteSave(name: string): Promise<void> {
    const s = this.find(name);
    await this.files.delete(s.dir);
    this.list = this.list.filter(x => x !== s);
  }

  private find(name: string): FolderSave {
    const s = this.list.find(x => x.name.toLowerCase() === name.toLowerCase());
    if (!s) { throw new MemoryCardError(`${name} is not on this card.`); }
    return s;
  }
}

