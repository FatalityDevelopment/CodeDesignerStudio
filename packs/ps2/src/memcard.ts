// PS2 memory card images (.ps2, as PCSX2 and Ps2Emulator keep them): the card's file system, read and edited in
// memory. Ported from Code Designer's MCManager (Ps2MemoryCard.cs), with the page ECC computed as the PS2's MCMAN
// (and PCSX2's FolderMemoryCard::CalculateECC) does, and saves exported and imported as .psu files.
//
// Layout: pages of 512 bytes (followed by 16 spare bytes holding the ECC on a 528-byte-page card), two pages to a
// cluster. Page 0 is the superblock; the indirect FAT list (ifc_list) names clusters listing the FAT's clusters;
// FAT entries have bit 31 set when in use, the rest naming the next cluster (0xFFFFFFFF ends a chain). Directories
// are arrays of 512-byte entries; the root's first two are "." and "..", and every save is a folder in the root.

export const MAGIC = 'Sony PS2 Memory Card Format ';
const PAGE = 512;
const SPARE = 16;
const ENTRY = 512;

const ALLOCATED = 0x8000_0000;
const NEXT_MASK = 0x7fff_ffff;
const FREE = 0x7fff_ffff;
const END = 0xffff_ffff;

/** Directory entry mode bits. */
export const Mode = {
  Read: 0x0001, Write: 0x0002, Execute: 0x0004, File: 0x0010, Dir: 0x0020, Bit0400: 0x0400, Hidden: 0x2000, Exists: 0x8000,
} as const;
const DIR_MODE = Mode.Dir | Mode.Exists | Mode.Read | Mode.Write | Mode.Execute | Mode.Bit0400; // 0x8427
const FILE_MODE = Mode.File | Mode.Exists | Mode.Read | Mode.Write | Mode.Execute | Mode.Bit0400; // 0x8417
const PARENT_MODE = Mode.Dir | Mode.Exists | Mode.Write | Mode.Execute | Mode.Bit0400 | Mode.Hidden; // 0xA426

export interface DirEntry {
  mode: number;
  /** Bytes for a file, entries for a folder. */
  length: number;
  created: Date;
  /** Relative to the first allocatable cluster. */
  cluster: number;
  parentEntry: number;
  modified: Date;
  attr: number;
  name: string;
}

export interface SaveFile { name: string; size: number; created: Date; modified: Date }

export interface Save {
  /** The folder's name: the game's id and the save's (BASCUS-97434SOCOM2). */
  name: string;
  created: Date;
  modified: Date;
  files: SaveFile[];
  /** Bytes the save takes on the card, in whole clusters. */
  sizeOnCard: number;
}

export class MemoryCardError extends Error {}

// ------------------------------------------------------------------ ECC

/** Per byte: its column parity bits (7) and, in bit 7, its parity. Equal to PCSX2's table. */
export const ECC_TABLE: Uint8Array = (() => {
  const parity = (v: number) => { let p = 0; for (; v; v &= v - 1) { p ^= 1; } return p; };
  const masks = [0x55, 0x33, 0x0f, 0x00, 0xaa, 0xcc, 0xf0];
  const table = new Uint8Array(256);
  for (let b = 0; b < 256; b++) {
    let v = parity(b) << 7;
    masks.forEach((m, i) => { v |= parity(b & m) << i; });
    table[b] = v;
  }
  return table;
})();

/** The 3-byte Hamming code of 128 data bytes. */
export function ecc128(data: Uint8Array, offset = 0): [number, number, number] {
  let e0 = 0; let e1 = 0; let e2 = 0;
  for (let i = 0; i < 0x80; i++) {
    const c = ECC_TABLE[data[offset + i]];
    e0 ^= c;
    if (c & 0x80) { e1 ^= ~i; e2 ^= i; }
  }
  return [~e0 & 0x77, ~e1 & 0x7f, ~e2 & 0x7f];
}

/** A page's 16 spare bytes: four ECCs, then zeros (as the PS2's MCMAN writes them). */
export function pageSpare(page: Uint8Array): Uint8Array {
  const spare = new Uint8Array(SPARE);
  for (let i = 0; i < 4; i++) { spare.set(ecc128(page, i * 0x80), i * 3); }
  return spare;
}

// ------------------------------------------------------------------ helpers

const u16 = (b: Uint8Array, o: number) => b[o] | (b[o + 1] << 8);
const u32 = (b: Uint8Array, o: number) => (b[o] | (b[o + 1] << 8) | (b[o + 2] << 16) | (b[o + 3] << 24)) >>> 0;
const put16 = (b: Uint8Array, o: number, v: number) => { b[o] = v & 0xff; b[o + 1] = (v >>> 8) & 0xff; };
const put32 = (b: Uint8Array, o: number, v: number) => { for (let i = 0; i < 4; i++) { b[o + i] = (v >>> (8 * i)) & 0xff; } };

/** The card's 8-byte time of day: in Japan time (UTC+9). */
export function readTod(b: Uint8Array, o: number): Date {
  const [sec, min, hour, day, month] = [b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5]];
  const year = u16(b, o + 6);
  if (month < 1 || month > 12 || day < 1 || day > 31 || year < 1) { return new Date(0); }
  return new Date(Date.UTC(year, month - 1, day, hour, min, sec) - 9 * 3600_000);
}

function writeTod(b: Uint8Array, o: number, date: Date): void {
  const jst = new Date(date.getTime() + 9 * 3600_000);
  b.set([0, jst.getUTCSeconds(), jst.getUTCMinutes(), jst.getUTCHours(), jst.getUTCDate(), jst.getUTCMonth() + 1], o);
  put16(b, o + 6, jst.getUTCFullYear());
}

export function parseEntry(raw: Uint8Array, offset = 0): DirEntry {
  const b = raw.subarray(offset, offset + ENTRY);
  let end = 64;
  while (end < ENTRY && b[end] !== 0) { end++; }
  return {
    mode: u16(b, 0), length: u32(b, 4), created: readTod(b, 8), cluster: u32(b, 16), parentEntry: u32(b, 20),
    modified: readTod(b, 24), attr: u32(b, 32), name: String.fromCharCode(...b.subarray(64, end)),
  };
}

export function packEntry(e: DirEntry): Uint8Array {
  const b = new Uint8Array(ENTRY);
  put16(b, 0, e.mode);
  put32(b, 4, e.length);
  writeTod(b, 8, e.created);
  put32(b, 16, e.cluster);
  put32(b, 20, e.parentEntry);
  writeTod(b, 24, e.modified);
  put32(b, 32, e.attr);
  const name = e.name.slice(0, 31);
  for (let i = 0; i < name.length; i++) { b[64 + i] = name.charCodeAt(i) & 0x7f; }
  return b;
}

const exists = (e: DirEntry) => (e.mode & Mode.Exists) !== 0;
const isDir = (e: DirEntry) => exists(e) && (e.mode & Mode.Dir) !== 0;
const isFile = (e: DirEntry) => exists(e) && (e.mode & Mode.File) !== 0;
const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

// ------------------------------------------------------------------ the card

export class MemoryCard {
  readonly image: Uint8Array;
  readonly pageSize: number;
  readonly pagesPerCluster: number;
  readonly clusterSize: number;
  readonly clustersPerCard: number;
  readonly hasEcc: boolean;
  private readonly rawPage: number;
  private readonly allocOffset: number;
  private readonly allocEnd: number;
  private readonly rootCluster: number;
  private readonly ifcList: number[];
  private fat: Uint32Array;

  /** Reads a card image (kept, and changed in place by edits). */
  constructor(image: Uint8Array) {
    if (image.length < PAGE) { throw new MemoryCardError('This file is too small to be a memory card.'); }
    const sb = image.subarray(0, PAGE);
    if (String.fromCharCode(...sb.subarray(0, 28)) !== MAGIC) {
      throw new MemoryCardError(sb.every(b => b === 0xff) || sb.every(b => b === 0)
        ? 'This memory card is not formatted yet.' : 'This is not a PS2 memory card (no "Sony PS2 Memory Card Format" signature).');
    }
    this.image = image;
    this.pageSize = u16(sb, 40) || PAGE;
    this.pagesPerCluster = u16(sb, 42) || 2;
    this.clusterSize = this.pageSize * this.pagesPerCluster;
    this.clustersPerCard = u32(sb, 48);
    this.allocOffset = u32(sb, 52);
    const allocEnd = u32(sb, 56);
    this.allocEnd = allocEnd === 0 || allocEnd > 1_000_000 ? this.clustersPerCard : allocEnd;
    this.rootCluster = u32(sb, 60);
    this.ifcList = Array.from({ length: 32 }, (_, i) => u32(sb, 80 + i * 4));
    this.hasEcc = image.length >= this.clustersPerCard * this.pagesPerCluster * (this.pageSize + SPARE);
    this.rawPage = this.hasEcc ? this.pageSize + SPARE : this.pageSize;
    if (image.length < this.clustersPerCard * this.pagesPerCluster * this.rawPage) {
      throw new MemoryCardError('The memory card file is shorter than its superblock says.');
    }
    this.fat = this.loadFat();
  }

  /** A freshly formatted card (8 MB, with ECC unless asked otherwise), as the PS2 formats one. */
  static format(options: { ecc?: boolean; sizeMb?: number } = {}): Uint8Array {
    const ecc = options.ecc ?? true;
    const clusterSize = PAGE * 2;
    const clustersPerCard = ((options.sizeMb ?? 8) * 1024 * 1024) / clusterSize;
    const pagesPerCard = clustersPerCard * 2;
    const perCluster = clusterSize / 4;
    const firstIfc = 8;
    const fatClusters = Math.min(perCluster, Math.ceil(clustersPerCard / perCluster));
    const allocOffset = firstIfc + 1 + fatClusters;
    const eraseBlocks = pagesPerCard / 16;
    const goodBlock1 = eraseBlocks - 1;
    const goodBlock2 = eraseBlocks - 2;
    const allocEnd = goodBlock2 * 8 - allocOffset;

    const raw = ecc ? PAGE + SPARE : PAGE;
    const image = new Uint8Array(pagesPerCard * raw).fill(0xff);
    // Erased flash reads as 0xFF; the spare of an erased page too. Pages written below get their ECC.
    const sb = new Uint8Array(PAGE);
    for (let i = 0; i < 28; i++) { sb[i] = MAGIC.charCodeAt(i); }
    for (let i = 0; i < 7; i++) { sb[28 + i] = '1.2.0.0'.charCodeAt(i); }
    put16(sb, 40, PAGE); put16(sb, 42, 2); put16(sb, 44, 16); put16(sb, 46, 0xff00);
    put32(sb, 48, clustersPerCard); put32(sb, 52, allocOffset); put32(sb, 56, allocEnd); put32(sb, 60, 0);
    put32(sb, 64, goodBlock1); put32(sb, 68, goodBlock2);
    for (let i = 0; i < 32; i++) { put32(sb, 80 + i * 4, i === 0 ? firstIfc : END); put32(sb, 208 + i * 4, END); }
    sb[336] = 0x02; // PS2 card
    sb[337] = 0x2b; // flags
    const writePage = (page: number, data: Uint8Array) => {
      image.set(data, page * raw);
      if (ecc) { image.set(pageSpare(data), page * raw + PAGE); }
    };
    const writeCluster = (cluster: number, data: Uint8Array) => {
      writePage(cluster * 2, data.subarray(0, PAGE));
      writePage(cluster * 2 + 1, data.subarray(PAGE, clusterSize));
    };
    writePage(0, sb);
    const ifc = new Uint8Array(clusterSize).fill(0xff);
    for (let i = 0; i < fatClusters; i++) { put32(ifc, i * 4, firstIfc + 1 + i); }
    writeCluster(firstIfc, ifc);
    for (let c = 0; c < fatClusters; c++) {
      const data = new Uint8Array(clusterSize);
      for (let j = 0; j < perCluster; j++) {
        const entry = c * perCluster + j;
        put32(data, j * 4, entry === 0 ? END : FREE);
      }
      writeCluster(firstIfc + 1 + c, data);
    }
    const now = new Date();
    const root = new Uint8Array(clusterSize);
    root.set(packEntry({ mode: DIR_MODE, length: 2, created: now, cluster: 0, parentEntry: 0, modified: now, attr: 0, name: '.' }), 0);
    root.set(packEntry({ mode: PARENT_MODE, length: 0, created: now, cluster: 0, parentEntry: 0, modified: now, attr: 0, name: '..' }), ENTRY);
    writeCluster(allocOffset, root);
    return image;
  }

  // ---------------------------------------------------------------- reading

  /** The card's size and free space, in bytes. */
  space(): { total: number; free: number } {
    let free = 0;
    for (const v of this.fat) { if ((v & ALLOCATED) === 0) { free++; } }
    return { total: this.allocEnd * this.clusterSize, free: free * this.clusterSize };
  }

  saves(): Save[] {
    return this.readDir(this.rootCluster).filter(e => isDir(e) && e.name !== '.' && e.name !== '..').map(e => {
      const files = this.readDir(e.cluster).filter(isFile);
      const clusters = this.chain(e.cluster).length + files.reduce((n, f) => n + (f.length ? this.chain(f.cluster).length : 0), 0);
      return {
        name: e.name, created: e.created, modified: e.modified, sizeOnCard: clusters * this.clusterSize,
        files: files.map(f => ({ name: f.name, size: f.length, created: f.created, modified: f.modified })),
      };
    });
  }

  readFile(save: string, file: string): Uint8Array {
    const dir = this.findSave(save);
    const entry = this.readDir(dir.cluster).find(f => isFile(f) && same(f.name, file));
    if (!entry) { throw new MemoryCardError(`${save} has no ${file}.`); }
    return this.readData(entry);
  }

  // ---------------------------------------------------------------- .psu

  /** A save as a .psu file. */
  exportPsu(save: string): Uint8Array {
    const dir = this.findSave(save);
    return writePsu({
      name: dir.name, created: dir.created, modified: dir.modified,
      files: this.readDir(dir.cluster).filter(isFile).map(f => ({ name: f.name, data: this.readData(f), created: f.created, modified: f.modified })),
    });
  }

  /** Copies a .psu's save onto the card; overwrite replaces a save of the same name. Returns its name. */
  importPsu(psu: Uint8Array, options: { overwrite?: boolean } = {}): string {
    return this.importSave(readPsu(psu), options);
  }

  /** Copies a save (read from any save file) onto the card; overwrite replaces a save of the same name. */
  importSave(save: PsuSave, options: { overwrite?: boolean } = {}): string {
    if (this.readDir(this.rootCluster).some(e => isDir(e) && same(e.name, save.name))) {
      if (!options.overwrite) { throw new MemoryCardError(`${save.name} is already on this card.`); }
      this.deleteSave(save.name);
    }
    const need = Math.ceil((save.files.length + 2) * ENTRY / this.clusterSize)
      + save.files.reduce((n, f) => n + Math.ceil(f.data.length / this.clusterSize), 0);
    if (need * this.clusterSize > this.space().free) {
      throw new MemoryCardError(`${save.name} needs ${need} KiB; the card has ${this.space().free / 1024} KiB free.`);
    }
    const root = this.readDir(this.rootCluster);
    const dirCluster = this.allocate(1)[0];
    const now = new Date();
    const entries: DirEntry[] = [
      { mode: DIR_MODE, length: save.files.length + 2, created: save.created, cluster: dirCluster, parentEntry: 0, modified: save.modified, attr: 0, name: '.' },
      { mode: PARENT_MODE, length: 0, created: now, cluster: this.rootCluster, parentEntry: 0, modified: now, attr: 0, name: '..' },
    ];
    for (const f of save.files) {
      const chain = f.data.length ? this.allocate(Math.ceil(f.data.length / this.clusterSize)) : [];
      this.writeData(chain, f.data);
      entries.push({ mode: FILE_MODE, length: f.data.length, created: f.created, cluster: chain[0] ?? 0, parentEntry: 0, modified: f.modified, attr: 0, name: f.name });
    }
    this.writeDir(dirCluster, entries);
    const entry: DirEntry = { mode: DIR_MODE, length: entries.length, created: save.created, cluster: dirCluster, parentEntry: 0, modified: save.modified, attr: 0, name: save.name };
    const slot = root.findIndex(e => !exists(e) && e.name !== '.' && e.name !== '..');
    if (slot >= 0) { root[slot] = entry; } else { root.push(entry); }
    const dot = root.findIndex(e => e.name === '.');
    if (dot >= 0) { root[dot] = { ...root[dot], length: root.length }; }
    this.writeDir(this.rootCluster, root);
    this.writeFat();
    return save.name;
  }

  deleteSave(name: string): void {
    const root = this.readDir(this.rootCluster);
    const i = root.findIndex(e => isDir(e) && same(e.name, name));
    if (i < 0) { throw new MemoryCardError(`${name} is not on this card.`); }
    for (const f of this.readDir(root[i].cluster)) {
      if (isFile(f) && f.length) { this.free(f.cluster); }
    }
    this.free(root[i].cluster);
    root[i] = { ...root[i], mode: 0 };
    this.writeDir(this.rootCluster, root);
    this.writeFat();
  }

  // ---------------------------------------------------------------- clusters

  private readPage(page: number): Uint8Array {
    const at = page * this.rawPage;
    return this.image.subarray(at, at + this.pageSize);
  }

  private writePage(page: number, data: Uint8Array): void {
    const at = page * this.rawPage;
    this.image.set(data.subarray(0, this.pageSize), at);
    if (this.hasEcc) { this.image.set(pageSpare(this.image.subarray(at, at + PAGE)), at + this.pageSize); }
  }

  private readCluster(absolute: number): Uint8Array {
    const out = new Uint8Array(this.clusterSize);
    for (let i = 0; i < this.pagesPerCluster; i++) { out.set(this.readPage(absolute * this.pagesPerCluster + i), i * this.pageSize); }
    return out;
  }

  private writeCluster(absolute: number, data: Uint8Array): void {
    for (let i = 0; i < this.pagesPerCluster; i++) {
      this.writePage(absolute * this.pagesPerCluster + i, data.subarray(i * this.pageSize, (i + 1) * this.pageSize));
    }
  }

  /** The FAT clusters, in order, through the indirect list. */
  private fatClusters(): number[] {
    const per = this.clusterSize / 4;
    const out: number[] = [];
    for (const ifc of this.ifcList) {
      if (ifc === 0 || ifc === END) { continue; }
      const list = this.readCluster(ifc);
      for (let j = 0; j < per; j++) {
        const c = u32(list, j * 4);
        if (c !== 0 && c !== END) { out.push(c); }
      }
    }
    return out;
  }

  private loadFat(): Uint32Array {
    const fat = new Uint32Array(this.allocEnd).fill(FREE);
    const per = this.clusterSize / 4;
    let n = 0;
    for (const c of this.fatClusters()) {
      const data = this.readCluster(c);
      for (let k = 0; k < per && n < this.allocEnd; k++) { fat[n++] = u32(data, k * 4); }
      if (n >= this.allocEnd) { break; }
    }
    return fat;
  }

  private writeFat(): void {
    const per = this.clusterSize / 4;
    this.fatClusters().forEach((c, i) => {
      const data = this.readCluster(c);
      for (let k = 0; k < per; k++) {
        const entry = i * per + k;
        if (entry < this.allocEnd) { put32(data, k * 4, this.fat[entry]); }
      }
      this.writeCluster(c, data);
    });
  }

  /** A chain's clusters, from its first (relative); stops at a loop or a bad link. */
  private chain(start: number): number[] {
    const out: number[] = [];
    const seen = new Set<number>();
    let c = start;
    while (c < this.allocEnd && !seen.has(c)) {
      out.push(c);
      seen.add(c);
      const v = this.fat[c];
      if (v === END || (v & ALLOCATED) === 0) { break; }
      c = v & NEXT_MASK;
    }
    return out;
  }

  private allocate(count: number): number[] {
    const out: number[] = [];
    for (let i = 0; i < this.allocEnd && out.length < count; i++) {
      if ((this.fat[i] & ALLOCATED) === 0) { out.push(i); this.fat[i] = END; }
    }
    if (out.length < count) { throw new MemoryCardError('The memory card is full.'); }
    out.forEach((c, i) => { this.fat[c] = i + 1 < out.length ? (ALLOCATED | out[i + 1]) >>> 0 : END; });
    return out;
  }

  private free(start: number): void {
    for (const c of this.chain(start)) { this.fat[c] = FREE; }
  }

  // ---------------------------------------------------------------- directories and files

  private readDir(start: number): DirEntry[] {
    const out: DirEntry[] = [];
    for (const c of this.chain(start)) {
      const data = this.readCluster(this.allocOffset + c);
      for (let o = 0; o < this.clusterSize; o += ENTRY) { out.push(parseEntry(data, o)); }
    }
    return out;
  }

  private writeDir(start: number, entries: DirEntry[]): void {
    const per = this.clusterSize / ENTRY;
    const needed = Math.max(1, Math.ceil(entries.length / per));
    const chain = this.chain(start);
    while (chain.length < needed) {
      const [next] = this.allocate(1);
      this.fat[chain[chain.length - 1]] = (ALLOCATED | next) >>> 0;
      chain.push(next);
    }
    chain.forEach((c, ci) => {
      const data = new Uint8Array(this.clusterSize);
      for (let i = 0; i < per; i++) {
        const e = entries[ci * per + i];
        if (e) { data.set(packEntry(e), i * ENTRY); }
      }
      this.writeCluster(this.allocOffset + c, data);
    });
  }

  private readData(entry: DirEntry): Uint8Array {
    if (!entry.length) { return new Uint8Array(0); }
    const chain = this.chain(entry.cluster);
    const out = new Uint8Array(chain.length * this.clusterSize);
    chain.forEach((c, i) => out.set(this.readCluster(this.allocOffset + c), i * this.clusterSize));
    return out.slice(0, entry.length);
  }

  private writeData(chain: number[], data: Uint8Array): void {
    chain.forEach((c, i) => {
      const cluster = new Uint8Array(this.clusterSize);
      cluster.set(data.subarray(i * this.clusterSize, (i + 1) * this.clusterSize));
      this.writeCluster(this.allocOffset + c, cluster);
    });
  }

  private findSave(name: string): DirEntry {
    const e = this.readDir(this.rootCluster).find(x => isDir(x) && same(x.name, name));
    if (!e) { throw new MemoryCardError(`${name} is not on this card.`); }
    return e;
  }
}

// ------------------------------------------------------------------ .psu files and icon.sys

export interface PsuSave {
  name: string;
  created: Date;
  modified: Date;
  files: Array<{ name: string; data: Uint8Array; created: Date; modified: Date }>;
}

export function readPsu(psu: Uint8Array): PsuSave {
  if (psu.length < ENTRY * 3) { throw new MemoryCardError('This .psu file is too short.'); }
  const head = parseEntry(psu, 0);
  if (!isDir(head) || !head.name || head.length < 2) { throw new MemoryCardError('This is not a .psu save (its first entry is not a folder).'); }
  let at = ENTRY * 3; // the folder, ".", ".."
  const files: PsuSave['files'] = [];
  for (let i = 0; i < head.length - 2; i++) {
    if (at + ENTRY > psu.length) { throw new MemoryCardError('The .psu file ends early.'); }
    const f = parseEntry(psu, at);
    at += ENTRY;
    if (!isFile(f)) { throw new MemoryCardError(`Entry ${i + 1} of the .psu is not a file.`); }
    if (at + f.length > psu.length) { throw new MemoryCardError(`${f.name} in the .psu is cut short.`); }
    files.push({ name: f.name, data: psu.slice(at, at + f.length), created: f.created, modified: f.modified });
    at += Math.ceil(f.length / 1024) * 1024;
  }
  return { name: head.name, created: head.created, modified: head.modified, files };
}

/** A .psu file: the folder's entry, "." and "..", then each file's entry and its data padded to 1 KiB. */
export function writePsu(save: PsuSave): Uint8Array {
  const base = { cluster: 0, parentEntry: 0, attr: 0, created: save.created, modified: save.modified };
  const parts: Uint8Array[] = [
    packEntry({ ...base, mode: DIR_MODE, length: save.files.length + 2, name: save.name }),
    packEntry({ ...base, mode: DIR_MODE, length: 0, name: '.' }),
    packEntry({ ...base, mode: PARENT_MODE, length: 0, name: '..' }),
  ];
  for (const f of save.files) {
    parts.push(packEntry({ ...base, mode: FILE_MODE, length: f.data.length, created: f.created, modified: f.modified, name: f.name }));
    const padded = new Uint8Array(Math.ceil(f.data.length / 1024) * 1024);
    padded.set(f.data);
    parts.push(padded);
  }
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}

/** A save's title from its icon.sys (Shift-JIS, two lines split at a byte offset), or undefined. */
export function iconSysTitle(iconSys: Uint8Array): string | undefined {
  if (iconSys.length < 0xc0 + 68 || String.fromCharCode(...iconSys.subarray(0, 4)) !== 'PS2D') { return undefined; }
  const raw = iconSys.subarray(0xc0, 0xc0 + 68);
  let end = 0;
  while (end + 1 < raw.length && (raw[end] || raw[end + 1])) { end += 2; }
  const split = Math.min(u16(iconSys, 6), end);
  let decoder: TextDecoder;
  try { decoder = new TextDecoder('shift_jis'); } catch { decoder = new TextDecoder('latin1'); }
  // Titles use full-width characters; show them as plain ones.
  const text = (b: Uint8Array) => decoder.decode(b).replace(/\0+$/, '').normalize('NFKC').trim();
  const lines = [text(raw.subarray(0, split)), text(raw.subarray(split, end))].filter(Boolean);
  return lines.length ? lines.join(' ') : undefined;
}
