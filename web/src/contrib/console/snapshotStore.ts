// Snapshots kept on disk, as Code Designer's snapshot manager kept them: a folder per snapshot under the game's
// snapshots folder (beside the console workspace, or in the user data folder without one), holding each memory
// space as a .bin, the screen as screenshot.png, and snapshot.json:
//
//   { "name": "Before the boss", "notes": "", "taken": 1764600000000, "frame": 12345,
//     "game": { "console": "ps2", "serial": "SCUS-97275", "title": "SOCOM II" }, "emulator": "Ps2Emulator 0.1.0",
//     "regions": [{ "space": "ee-ram", "address": 0, "length": 33554432, "file": "ee-ram.bin" }],
//     "screenshot": "screenshot.png" }
//
// Unlike the emulator's own snapshots (Snapshots.Take), these outlast the emulator: they can be compared, opened as
// memory dumps, put back into memory, and read for an address's history across every one of them.
//
// Memory alone cannot bring a running game back: the CPUs, DMA, timers and the GS go on from where they are, and the
// game soon hangs. So where the emulator saves whole-machine states (state.save / state.load), a snapshot also keeps
// one (`"state": "machine.state"`, written by the emulator), and restoring loads it.

import { basename, dirname, environment, fs, joinPath, type FileEntry } from '../../platform/fileSystem';
import { normalizeSerial } from '../../platform/gameInfo';
import { fromBase64, toBase64, type MemorySpace } from './cdp';
import { cdp, description, hasCapability, status } from './consoleService';
import { activeWorkspace } from './consoleWorkspace';
import { physicalOf } from './regionCode';

export interface SnapshotRegion { space: string; address: number; length: number; file: string }

export interface SavedSnapshot {
  /** Its folder. */
  dir: string;
  name: string;
  notes?: string;
  taken: number;
  frame?: number;
  game?: { console: string; serial?: string; title?: string };
  emulator?: string;
  regions: SnapshotRegion[];
  screenshot?: string;
  /** The emulator's save state of the whole machine at that moment, when it could save one. */
  state?: string;
}

/** The machine state's file in a snapshot folder. */
const STATE_FILE = 'machine.state';

/** Bytes read or written per request (the protocol allows 64 MiB a message). */
const CHUNK = 8 << 20;
const INFO = 'snapshot.json';

/** Where a game's snapshots are kept. */
export async function snapshotsFolder(serial?: string): Promise<string> {
  const ws = activeWorkspace();
  const root = ws ? joinPath(dirname(ws.path), 'snapshots') : joinPath((await environment()).userDataDir, 'snapshots');
  return joinPath(root, serial ? normalizeSerial(serial).replace(/[^\w.-]/g, '_') : 'no-game');
}

/** Makes a folder and the folders above it that are missing. */
async function makeFolders(dir: string): Promise<void> {
  const missing: string[] = [];
  for (let at = dir; at && dirname(at) !== at; at = dirname(at)) {
    try { if ((await fs.stat(at)).type === 'directory') { break; } } catch { /* missing */ }
    missing.unshift(at);
  }
  for (const folder of missing) { await fs.mkdir(folder); }
}

const encode = (v: unknown) => new TextEncoder().encode(`${JSON.stringify(v, null, 2)}\n`);

export function parseSnapshot(dir: string, text: string): SavedSnapshot {
  const raw = JSON.parse(text) as Partial<SavedSnapshot>;
  const regions = (Array.isArray(raw.regions) ? raw.regions : []).filter(r => r && typeof r.space === 'string' && typeof r.file === 'string')
    .map(r => ({ space: r.space, address: Number(r.address) || 0, length: Number(r.length) || 0, file: basename(r.file) }));
  return {
    dir, regions,
    name: typeof raw.name === 'string' && raw.name ? raw.name : basename(dir),
    ...(typeof raw.notes === 'string' && raw.notes ? { notes: raw.notes } : {}),
    taken: Number(raw.taken) || 0,
    ...(typeof raw.frame === 'number' ? { frame: raw.frame } : {}),
    ...(raw.game && typeof raw.game === 'object' ? { game: raw.game } : {}),
    ...(typeof raw.emulator === 'string' ? { emulator: raw.emulator } : {}),
    ...(typeof raw.screenshot === 'string' ? { screenshot: basename(raw.screenshot) } : {}),
    ...(typeof raw.state === 'string' && raw.state ? { state: basename(raw.state) } : {}),
  };
}

function info(s: SavedSnapshot): object {
  const { dir: _, ...rest } = s;
  return rest;
}

/** A game's snapshots, newest first. */
export async function listSnapshots(serial?: string): Promise<SavedSnapshot[]> {
  const folder = await snapshotsFolder(serial);
  let entries: FileEntry[];
  try { entries = await fs.list(folder); } catch { return []; }
  const out: SavedSnapshot[] = [];
  await Promise.all(entries.filter(e => e.type === 'directory').map(async e => {
    try { out.push(parseSnapshot(e.path, new TextDecoder().decode((await fs.read(joinPath(e.path, INFO))).bytes))); } catch { /* not a snapshot */ }
  }));
  return out.sort((a, b) => b.taken - a.taken);
}

/** Every game's snapshots (the folders beside the game's), newest first, each with its game folder's name. */
export async function listAllSnapshots(): Promise<SavedSnapshot[]> {
  const root = dirname(await snapshotsFolder());
  let games: FileEntry[];
  try { games = await fs.list(root); } catch { return []; }
  const all: SavedSnapshot[] = [];
  for (const game of games.filter(g => g.type === 'directory')) {
    let entries: FileEntry[];
    try { entries = await fs.list(game.path); } catch { continue; }
    await Promise.all(entries.filter(e => e.type === 'directory').map(async e => {
      try { all.push(parseSnapshot(e.path, new TextDecoder().decode((await fs.read(joinPath(e.path, INFO))).bytes))); } catch { /* not a snapshot */ }
    }));
  }
  return all.sort((a, b) => b.taken - a.taken);
}

/** The memory spaces a snapshot can hold: memory (not I/O), at most 64 MiB each. */
export function snapshotSpaces(): MemorySpace[] {
  return (description()?.spaces ?? []).filter(s => s.size > 0 && s.size <= 64 << 20 && s.kind !== 'SPACE_KIND_CPU_BUS' && !/io|register/i.test(s.kind));
}

/** The spaces snapshotted unless chosen otherwise: the CPUs' RAM and scratchpad. */
export function defaultSnapshotSpaces(): string[] {
  const ids = snapshotSpaces().map(s => s.id);
  const preferred = ['ee-ram', 'scratchpad', 'iop-ram'].filter(id => ids.includes(id));
  return preferred.length ? preferred : ids.slice(0, 1);
}

async function readSpace(space: MemorySpace, onProgress?: (done: number) => void): Promise<Uint8Array> {
  const out = new Uint8Array(space.size);
  for (let at = 0; at < space.size; at += CHUNK) {
    const length = Math.min(CHUNK, space.size - at);
    const reply = await cdp<{ data: string }>('Memory', 'Read', { range: { space: space.id, address: at, length }, peek: true });
    out.set(fromBase64(reply.data).subarray(0, length), at);
    onProgress?.(at + length);
  }
  return out;
}

const folderName = (taken: number, name: string) => {
  const d = new Date(taken);
  const pad = (n: number) => String(n).padStart(2, '0');
  const stamp = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}-${pad(d.getMinutes())}-${pad(d.getSeconds())}`;
  return `${stamp} ${name.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '_').trim()}`.trim().slice(0, 100);
};

type WireFrame = { data: string; frame?: number | string; width?: number; height?: number; format?: string };

/** The screen as a PNG: as the emulator sends it, or raw RGBA (Ps2Emulator's) encoded here. */
async function screenshotPng(): Promise<{ bytes: Uint8Array; frame?: number } | undefined> {
  let shot: WireFrame;
  try { shot = await cdp<WireFrame>('Media', 'Screenshot', { format: 'IMAGE_FORMAT_PNG' }); }
  catch { shot = await cdp<WireFrame>('Media', 'Screenshot', { format: 'IMAGE_FORMAT_RGBA8' }); }
  if (!shot.data) { return undefined; }
  const frame = shot.frame !== undefined ? Number(shot.frame) : undefined;
  const bytes = fromBase64(shot.data);
  if (shot.format !== 'IMAGE_FORMAT_RGBA8') { return { bytes, frame }; }
  const width = Number(shot.width);
  const height = Number(shot.height);
  if (!width || !height || bytes.length < width * height * 4) { return undefined; }
  const canvas = new OffscreenCanvas(width, height);
  const pixels = new Uint8ClampedArray(width * height * 4);
  pixels.set(bytes.subarray(0, width * height * 4));
  // The PS2's alpha is not the screen's: show every pixel.
  for (let i = 3; i < pixels.length; i += 4) { pixels[i] = 255; }
  canvas.getContext('2d')!.putImageData(new ImageData(pixels, width, height), 0, 0);
  const blob = await canvas.convertToBlob({ type: 'image/png' });
  return { bytes: new Uint8Array(await blob.arrayBuffer()), frame };
}

/** Reads the chosen spaces (and the screen) from the emulator and saves them as a snapshot of the running game. */
export async function takeSnapshot(name: string, spaceIds: string[], onProgress?: (text: string) => void): Promise<SavedSnapshot> {
  const d = description();
  if (!d || status().state !== 'connected') { throw new Error('Start the emulator first.'); }
  const spaces = snapshotSpaces().filter(s => spaceIds.includes(s.id));
  if (!spaces.length) { throw new Error('Choose what memory to keep.'); }
  const taken = Date.now();
  const dir = joinPath(await snapshotsFolder(d.game?.serial), folderName(taken, name));
  await makeFolders(dir);
  const regions: SnapshotRegion[] = [];
  let frame: number | undefined;
  for (const space of spaces) {
    const bytes = await readSpace(space, done => onProgress?.(`${space.name}: ${Math.round((done / space.size) * 100)}%`));
    const file = `${space.id.replace(/[^\w.-]/g, '_')}.bin`;
    await fs.write(joinPath(dir, file), bytes, { create: true });
    regions.push({ space: space.id, address: 0, length: space.size, file });
  }
  // The whole machine, written by the emulator itself (it runs on this machine, as Studio starts it).
  let state: string | undefined;
  if (hasCapability('state.save')) {
    onProgress?.('Machine state…');
    try {
      await cdp('State', 'Save', { path: joinPath(dir, STATE_FILE) });
      state = STATE_FILE;
    } catch { /* memory only: restoring it may not resume the game */ }
  }
  let screenshot: string | undefined;
  try {
    const png = await screenshotPng();
    if (png) {
      await fs.write(joinPath(dir, 'screenshot.png'), png.bytes, { create: true });
      screenshot = 'screenshot.png';
      frame = png.frame;
    }
  } catch { /* no screen to keep */ }
  const s: SavedSnapshot = {
    dir, name, taken, regions,
    ...(frame !== undefined ? { frame } : {}),
    game: { console: d.system.id, ...(d.game?.serial ? { serial: normalizeSerial(d.game.serial) } : {}), ...(d.game?.title ? { title: d.game.title } : {}) },
    emulator: [status().hello?.emulator_name, status().hello?.emulator_version].filter(Boolean).join(' ') || undefined,
    ...(screenshot ? { screenshot } : {}),
    ...(state ? { state } : {}),
  };
  await fs.write(joinPath(dir, INFO), encode(info(s)), { create: true });
  return s;
}

/** Changes a snapshot's name or notes. */
export async function updateSnapshot(s: SavedSnapshot, change: { name?: string; notes?: string }): Promise<SavedSnapshot> {
  const next: SavedSnapshot = { ...s, ...change };
  if (!next.notes) { delete next.notes; }
  await fs.write(joinPath(s.dir, INFO), encode(info(next)));
  return next;
}

export async function deleteSnapshot(s: SavedSnapshot): Promise<void> {
  await fs.delete(s.dir);
}

/** Whether restoring `s` puts the whole machine back (its save state, loaded by the emulator), not only memory. */
export function restoresMachine(s: SavedSnapshot): boolean {
  return !!s.state && hasCapability('state.load');
}

/**
 * Puts a snapshot back into the emulator: its machine state where it has one and the emulator loads states, else its
 * memory (the spaces it has that the emulator has). Returns the bytes put back.
 */
export async function restoreSnapshot(s: SavedSnapshot, onProgress?: (text: string) => void): Promise<number> {
  if (restoresMachine(s)) {
    onProgress?.('Machine state…');
    const path = joinPath(s.dir, s.state!);
    await cdp('State', 'Load', { path });
    return (await fs.stat(path)).size;
  }
  const spaces = new Map((description()?.spaces ?? []).map(sp => [sp.id, sp]));
  let written = 0;
  for (const r of s.regions) {
    const space = spaces.get(r.space);
    if (!space || !space.writable) { continue; }
    const bytes = (await fs.read(joinPath(s.dir, r.file))).bytes;
    const length = Math.min(bytes.length, r.length, space.size - r.address);
    for (let at = 0; at < length; at += CHUNK) {
      const part = bytes.subarray(at, Math.min(length, at + CHUNK));
      await cdp('Memory', 'Write', { address: { space: r.space, address: r.address + at }, data: toBase64(part) });
      written += part.length;
      onProgress?.(`${space.name}: ${Math.round(((at + part.length) / length) * 100)}%`);
    }
  }
  return written;
}

export interface HistoryEntry { snapshot: SavedSnapshot; data: Uint8Array }

/**
 * The bytes at an address (as `space` addresses it: a CPU's code space or a memory space) in each snapshot that
 * holds it, oldest first.
 */
export async function addressHistory(snapshots: SavedSnapshot[], space: string, address: number, length = 4): Promise<HistoryEntry[]> {
  const where = physicalOf(space, address, description()?.spaces ?? []) ?? { space, address };
  const out: HistoryEntry[] = [];
  for (const s of [...snapshots].sort((a, b) => a.taken - b.taken)) {
    const r = s.regions.find(x => x.space === where.space && where.address >= x.address && where.address + length <= x.address + x.length);
    if (!r) { continue; }
    try {
      const data = (await fs.readRange(joinPath(s.dir, r.file), where.address - r.address, length)).bytes;
      if (data.length === length) { out.push({ snapshot: s, data }); }
    } catch { /* the file is gone */ }
  }
  return out;
}
