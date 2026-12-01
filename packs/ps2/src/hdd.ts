// PS2 hard disk images (HDD.raw, as PCSX2 keeps them): the APA partition table, each partition's attribute area
// (the installed game's icon and boot files the HDD browser shows) and the PFS file system inside it. Read through
// a ranged reader, since images are many gigabytes. Ported from Code Designer's Ps2HddImage (read side).
//
// APA: 512-byte sectors. Every partition starts with a 1 KiB header (checksum, "APA\0", next and previous header
// sectors, its id, start, length, type, flags, sub-partition count, creation time, main partition, and at 0x200 its
// sub-partitions' start and length); sector 0 is the first, and `next` links them in a ring. Sub-partitions extend a
// main one and are not listed on their own.
//
// The attribute area at 0x1000 into a partition starts "PS2ICON3D", then (offset, size) pairs, relative to the area,
// for system.cnf, icon.sys (the text "PS2X" form), list.ico, del.ico, boot.kelf and boot.kirx.
//
// PFS: the superblock is at sector 8192 of the partition (magic "PFS\0", zone size in bytes, sub-partition count,
// the log's and the root directory's inode). Blocks are (number, sub-partition, count) in zones; an inode is 1 KiB:
// data[0] is the inode itself, data[1..113] its first blocks, and further segment inodes (next_segment) hold 123
// more each. Directory entries are (inode, sub, name length, entry length & 0xFFF, name), 4-byte aligned.

import type { IconSys, Rgb, Vec3 } from './icon';

export const SECTOR = 512;
const APA_MAGIC = 0x0041_5041;
const PFS_MAGIC = 0x5046_5300;
const PFS_SUPER_SECTOR = 8192;
const ATTRIBUTE_AREA = 0x1000;
const ATTRIBUTE_MAX = 4 * 1024 * 1024;
const INODE = 1024;
const DIRECT_BLOCKS = 114;
const SEGMENT_BLOCKS = 123;
const MAX_PARTITIONS = 4096;

export class HddError extends Error {}

/** A ranged reader over the image: `read` returns fewer bytes only past the end. */
export interface DiskReader {
  size: number;
  read(offset: number, length: number): Promise<Uint8Array>;
}

export interface Partition {
  id: string;
  /** Header sector, and the first sector of the partition. */
  start: number;
  /** Sectors, sub-partitions included. */
  length: number;
  type: number;
  flags: number;
  created: Date;
  subs: Array<{ start: number; length: number }>;
}

export interface HeaderFile { name: string; offset: number; size: number }

export interface PfsEntry {
  name: string;
  directory: boolean;
  size: number;
  created: Date;
  modified: Date;
}

const HEADER_NAMES = ['system.cnf', 'icon.sys', 'list.ico', 'del.ico', 'boot.kelf', 'boot.kirx'];

const u16 = (b: Uint8Array, o: number) => b[o] | (b[o + 1] << 8);
const u32 = (b: Uint8Array, o: number) => (b[o] | (b[o + 1] << 8) | (b[o + 2] << 16) | (b[o + 3] << 24)) >>> 0;
const u64 = (b: Uint8Array, o: number) => u32(b, o) + u32(b, o + 4) * 2 ** 32;

function ascii(b: Uint8Array, at: number, len: number): string {
  let s = '';
  for (let i = at; i < at + len && b[i]; i++) { s += String.fromCharCode(b[i]); }
  return s;
}

/** The PS2's 8-byte time (seconds, minutes, hours, day, month, year), kept in Japan time (UTC+9). */
export function readTime(b: Uint8Array, o: number): Date {
  const [sec, min, hour, day, month] = [b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5]];
  const year = u16(b, o + 6);
  if (month < 1 || month > 12 || day < 1 || day > 31 || year < 1) { return new Date(0); }
  return new Date(Date.UTC(year, month - 1, day, hour, min, sec) - 9 * 3600_000);
}

export function parsePartition(h: Uint8Array, sector: number): Partition & { next: number; main: number } {
  const nsub = Math.min(u32(h, 0x4c), 64);
  return {
    id: ascii(h, 0x10, 32),
    start: u32(h, 0x40) || sector,
    length: u32(h, 0x44),
    type: u16(h, 0x48),
    flags: u16(h, 0x4a),
    created: readTime(h, 0x50),
    next: u32(h, 0x08),
    main: u32(h, 0x58),
    subs: Array.from({ length: nsub }, (_, i) => ({ start: u32(h, 0x200 + i * 8), length: u32(h, 0x204 + i * 8) })),
  };
}

interface Block { number: number; sub: number; count: number }
const block = (b: Uint8Array, o: number): Block => ({ number: u32(b, o), sub: u16(b, o + 4), count: u16(b, o + 6) });

interface Inode {
  next: Block;
  data: Block[];
  mode: number;
  created: Date;
  modified: Date;
  size: number;
  blocks: number;
}

function parseInode(b: Uint8Array): Inode {
  return {
    next: block(b, 0x10),
    data: Array.from({ length: DIRECT_BLOCKS }, (_, i) => block(b, 0x28 + i * 8)),
    mode: u16(b, 0x3b8),
    created: readTime(b, 0x3c8),
    modified: readTime(b, 0x3d0),
    size: u64(b, 0x3d8),
    blocks: u32(b, 0x3e4),
  };
}

const isDir = (mode: number) => (mode & 0xf000) === 0x1000;

/** A partition's PFS file system. */
export class Pfs {
  constructor(private readonly disk: DiskReader, private readonly part: Partition, private readonly zone: number, private readonly root: Block) {}

  private offset(b: Block): number {
    const base = b.sub === 0 ? this.part.start : this.part.subs[b.sub - 1]?.start;
    if (base === undefined) { throw new HddError(`A block is in sub-partition ${b.sub}, which ${this.part.id} does not have.`); }
    return base * SECTOR + b.number * this.zone;
  }

  private async inode(b: Block): Promise<Inode> {
    const raw = await this.disk.read(this.offset(b), INODE);
    if (raw.length < INODE) { throw new HddError('An inode is past the end of the image.'); }
    return parseInode(raw);
  }

  /** An inode's data blocks in order, following its segment inodes. */
  private async blocks(inode: Inode): Promise<Block[]> {
    const out: Block[] = [];
    let segment = inode;
    const seen = new Set<string>();
    for (let i = 1; i < inode.blocks; i++) {
      const local = i < DIRECT_BLOCKS ? i : (i - DIRECT_BLOCKS) % SEGMENT_BLOCKS;
      if (i >= DIRECT_BLOCKS && local === 0) {
        const key = `${segment.next.sub}:${segment.next.number}`;
        if (!segment.next.number || seen.has(key)) { break; }
        seen.add(key);
        segment = await this.inode(segment.next);
        continue; // the segment's data[0] is itself
      }
      const b = segment.data[local];
      if (b?.count) { out.push(b); }
    }
    return out;
  }

  private async data(inode: Inode, limit = inode.size): Promise<Uint8Array> {
    const out = new Uint8Array(Math.min(limit, inode.size));
    let at = 0;
    for (const b of await this.blocks(inode)) {
      if (at >= out.length) { break; }
      const bytes = await this.disk.read(this.offset(b), Math.min(b.count * this.zone, out.length - at));
      out.set(bytes, at);
      at += bytes.length;
    }
    return out.subarray(0, at);
  }

  private async dirEntries(dir: Inode): Promise<Array<{ name: string; ref: Block }>> {
    const raw = await this.data(dir);
    const out: Array<{ name: string; ref: Block }> = [];
    for (let o = 0; o + 8 <= raw.length;) {
      const len = u16(raw, o + 6) & 0xfff;
      if (!len || len & 3 || o + len > raw.length) { break; }
      const nameLen = raw[o + 5];
      const name = ascii(raw, o + 8, nameLen);
      if (nameLen && name !== '.' && name !== '..') { out.push({ name, ref: { number: u32(raw, o), sub: raw[o + 4], count: 1 } }); }
      o += len;
    }
    return out;
  }

  private async resolve(path: string[]): Promise<Inode> {
    let node = await this.inode(this.root);
    for (const part of path) {
      if (!isDir(node.mode)) { throw new HddError(`${part}'s folder is a file.`); }
      const e = (await this.dirEntries(node)).find(x => x.name.toLowerCase() === part.toLowerCase());
      if (!e) { throw new HddError(`${path.join('/')} is not in ${this.part.id}.`); }
      node = await this.inode(e.ref);
    }
    return node;
  }

  /** A folder's entries, folders first. */
  async list(path: string[] = []): Promise<PfsEntry[]> {
    const dir = await this.resolve(path);
    if (!isDir(dir.mode)) { throw new HddError(`${path.join('/')} is a file.`); }
    const out: PfsEntry[] = [];
    for (const e of await this.dirEntries(dir)) {
      try {
        const n = await this.inode(e.ref);
        out.push({ name: e.name, directory: isDir(n.mode), size: isDir(n.mode) ? 0 : n.size, created: n.created, modified: n.modified });
      } catch {
        out.push({ name: e.name, directory: false, size: 0, created: new Date(0), modified: new Date(0) });
      }
    }
    return out.sort((a, b) => Number(b.directory) - Number(a.directory) || a.name.localeCompare(b.name));
  }

  async read(path: string[], limit = 64 * 1024 * 1024): Promise<Uint8Array> {
    const node = await this.resolve(path);
    if (isDir(node.mode)) { throw new HddError(`${path.join('/')} is a folder.`); }
    if (node.size > limit) { throw new HddError(`${path.at(-1)} is ${(node.size / 1024 / 1024).toFixed(0)} MiB; files over ${limit / 1024 / 1024} MiB are not read.`); }
    return this.data(node);
  }
}

export class HddImage {
  private constructor(readonly disk: DiskReader, readonly partitions: Partition[]) {}

  /** Reads the partition table: the main partitions that are in use, in disk order. */
  static async open(disk: DiskReader): Promise<HddImage> {
    const first = await disk.read(0, 1024);
    if (first.length < 1024 || u32(first, 4) !== APA_MAGIC) {
      throw new HddError('This is not a PS2 hard disk image (no APA partition table).');
    }
    const parts: Partition[] = [];
    const seen = new Set<number>([0]);
    for (let sector = parsePartition(first, 0).next; sector && !seen.has(sector) && seen.size < MAX_PARTITIONS;) {
      seen.add(sector);
      if (sector * SECTOR + 1024 > disk.size) { break; }
      const h = await disk.read(sector * SECTOR, 1024);
      if (u32(h, 4) !== APA_MAGIC) { break; }
      const p = parsePartition(h, sector);
      // Sub-partitions (flags bit 0) belong to a main one; an empty id is free space.
      if (!(p.flags & 1) && !p.main && p.id && p.type) {
        const { next: _n, main: _m, ...part } = p;
        parts.push(part);
      }
      sector = p.next;
    }
    return new HddImage(disk, parts);
  }

  partition(id: string): Partition {
    const p = this.partitions.find(x => x.id.toLowerCase() === id.toLowerCase());
    if (!p) { throw new HddError(`${id} is not on this disk.`); }
    return p;
  }

  /** The partition's attribute-area files (an installed game's icon and boot files); none when it has no area. */
  async headerFiles(p: Partition): Promise<HeaderFile[]> {
    const area = await this.disk.read(p.start * SECTOR + ATTRIBUTE_AREA, SECTOR);
    if (ascii(area, 0, 9) !== 'PS2ICON3D') { return []; }
    const out: HeaderFile[] = [];
    for (let i = 0; i < 62; i++) {
      const offset = u32(area, 0x10 + i * 8);
      const size = u32(area, 0x14 + i * 8);
      if (!size) { continue; }
      if (!offset || offset + size > ATTRIBUTE_MAX) { continue; }
      out.push({ name: HEADER_NAMES[i] ?? `header_${i}`, offset, size });
    }
    return out;
  }

  async readHeaderFile(p: Partition, file: HeaderFile): Promise<Uint8Array> {
    return this.disk.read(p.start * SECTOR + ATTRIBUTE_AREA + file.offset, file.size);
  }

  /** The partition's file system, or null when it has none. */
  async pfs(p: Partition): Promise<Pfs | null> {
    const sb = await this.disk.read((p.start + PFS_SUPER_SECTOR) * SECTOR, SECTOR);
    if (sb.length < 40 || u32(sb, 0) !== PFS_MAGIC) { return null; }
    const zone = u32(sb, 16) || 8192;
    const root = block(sb, 32);
    if (!root.number && !root.sub) { return null; }
    return new Pfs(this.disk, p, zone, root);
  }
}

/**
 * Reads the HDD browser's text icon.sys ("PS2X", then key = value lines): title0 and title1, the background's
 * alpha (bgcola) and corner colours (bgcol0-3), the lights (lightdir0-2, lightcolamb, lightcol0-2). Colours are
 * 0-255, lights scaled as the PS2 does (0x80 is full).
 */
export function parsePs2xIconSys(bytes: Uint8Array, models: { normal: string; delete: string }): IconSys | undefined {
  const text = new TextDecoder('latin1').decode(bytes);
  if (!text.startsWith('PS2X')) { return undefined; }
  const v = new Map<string, string>();
  for (const line of text.split(/\r?\n/)) {
    const m = /^\s*([A-Za-z0-9_]+)\s*=\s*(.*?)\s*$/.exec(line);
    if (m) { v.set(m[1].toLowerCase(), m[2]); }
  }
  const nums = (key: string, n: number, fallback: number) => {
    const parts = (v.get(key) ?? '').split(',').map(x => Number(x.trim()));
    return Array.from({ length: n }, (_, i) => (Number.isFinite(parts[i]) && v.has(key) ? parts[i] : fallback));
  };
  const rgb = (key: string, fallback: number) => nums(key, 3, fallback) as Rgb;
  const light = (key: string) => nums(key, 3, 0).map(x => x / 128) as Rgb;
  return {
    title: [v.get('title0'), v.get('title1')].filter(Boolean).join(' '),
    backgroundAlpha: nums('bgcola', 1, 0x80)[0],
    background: [rgb('bgcol0', 0), rgb('bgcol1', 0), rgb('bgcol2', 0), rgb('bgcol3', 0)],
    lightDirections: [nums('lightdir0', 3, 0) as Vec3, nums('lightdir1', 3, 0) as Vec3, nums('lightdir2', 3, 0) as Vec3],
    lightColors: [light('lightcol0'), light('lightcol1'), light('lightcol2')],
    ambient: light('lightcolamb'),
    iconFiles: { normal: models.normal, copy: models.normal, delete: models.delete },
  };
}

/**
 * A reader that fetches whole 64 KiB chunks and keeps the last `keep` of them, so walking inodes and folders does
 * not ask the server for every 1 KiB on its own.
 */
export function cachedReader(size: number, fetch: (offset: number, length: number) => Promise<Uint8Array>, keep = 256): DiskReader {
  const CHUNK = 64 * 1024;
  const chunks = new Map<number, Promise<Uint8Array>>();
  const chunk = (n: number) => {
    let c = chunks.get(n);
    if (c) { chunks.delete(n); } else {
      c = fetch(n * CHUNK, CHUNK);
      c.catch(() => chunks.delete(n));
    }
    chunks.set(n, c); // most recent last
    while (chunks.size > keep) { chunks.delete(chunks.keys().next().value!); }
    return c;
  };
  return {
    size,
    async read(offset, length) {
      const end = Math.min(size, offset + length);
      if (end <= offset) { return new Uint8Array(0); }
      // Large reads (file data) go straight through.
      if (end - offset > 4 * CHUNK) { return fetch(offset, end - offset); }
      const out = new Uint8Array(end - offset);
      for (let n = Math.floor(offset / CHUNK); n * CHUNK < end; n++) {
        const c = await chunk(n);
        const from = Math.max(offset, n * CHUNK);
        const to = Math.min(end, n * CHUNK + c.length);
        if (to > from) { out.set(c.subarray(from - n * CHUNK, to - n * CHUNK), from - offset); }
      }
      return out;
    },
  };
}
