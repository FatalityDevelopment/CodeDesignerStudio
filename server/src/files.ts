// The workbench's file system, over HTTP: the Explorer, editors, quick open and settings read and write files
// through these routes (all behind the origin check in main.ts). Paths are absolute host paths.
//
//   GET  /api/env                         home folder, user data folder, settings file
//   GET  /api/fs/roots                    drives (Windows) or /
//   GET  /api/fs/places                   {places: [{name, path}], drives: [{path, label, kind}]} for the file dialog
//   GET  /api/fs/stat?path=               {type, size, mtime}
//   GET  /api/fs/list?path=               a folder's entries, folders first
//   GET  /api/fs/read?path=               the bytes (X-Mtime header)
//   GET  /api/fs/read?path=&offset=&length=  bytes from offset (up to 64 MiB; fewer at the end), for disk images
//                                         of any size (X-Size header: the whole file's)
//   PUT  /api/fs/write?path=&create=&overwrite=   body = bytes → {mtime}
//   PUT  /api/fs/write?path=&offset=       body = bytes written over the file from offset (it must exist) → {mtime}
//   POST /api/fs/mkdir?path=
//   POST /api/fs/rename?from=&to=&overwrite=
//   POST /api/fs/delete?path=             files and folders (recursive)
//   GET  /api/fs/files?root=&exclude=     every file under root (relative paths), for quick open
//   WS   /api/fs/watch?path=              {changes:[{path, kind}]} as files change under path

import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, open, readdir, readFile, rename, rm, stat, writeFile } from 'node:fs/promises';
import { watch, type FSWatcher } from 'node:fs';
import { homedir } from 'node:os';
import { basename, isAbsolute, join, relative, resolve, sep } from 'node:path';
import type { IncomingMessage, ServerResponse } from 'node:http';
import type { WebSocket } from 'ws';

export const MAX_FILE_BYTES = 64 * 1024 * 1024;
export const MAX_LISTED_FILES = 50_000;
export const DEFAULT_EXCLUDES = ['.git', 'node_modules', 'target', 'dist', 'bin', 'obj', '.vs'];

/** Writes `data` over a file from `offset`, leaving the rest as it is (the file must exist). */
export async function writeRange(path: string, offset: number, data: Uint8Array): Promise<void> {
  if (!Number.isSafeInteger(offset) || offset < 0) { throw new HttpError(400, 'offset is a whole number of bytes'); }
  const file = await open(path, 'r+');
  try {
    let done = 0;
    while (done < data.length) {
      const { bytesWritten } = await file.write(data, done, data.length - done, offset + done);
      done += bytesWritten;
    }
  } finally {
    await file.close();
  }
}

/** Reads up to `length` bytes of a file from `offset` (fewer past its end). */
export async function readRange(path: string, offset: number, length: number): Promise<Buffer> {
  if (!Number.isSafeInteger(offset) || offset < 0 || !Number.isSafeInteger(length) || length < 0) {
    throw new HttpError(400, 'offset and length are whole numbers of bytes');
  }
  if (length > MAX_FILE_BYTES) { throw new HttpError(413, 'Ranges over 64 MiB are not read at once'); }
  const file = await open(path, 'r');
  try {
    const buf = Buffer.alloc(length);
    let got = 0;
    while (got < length) {
      const { bytesRead } = await file.read(buf, got, length - got, offset + got);
      if (!bytesRead) { break; }
      got += bytesRead;
    }
    return buf.subarray(0, got);
  } finally {
    await file.close();
  }
}

export class HttpError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

/** A request's path parameter as an absolute, normalised path. */
export function requirePath(value: string | null, name = 'path'): string {
  if (!value) { throw new HttpError(400, `${name} is required`); }
  if (!isAbsolute(value)) { throw new HttpError(400, `${name} must be absolute: ${value}`); }
  return resolve(value);
}

/** Node's error codes as HTTP statuses. */
export function statusFor(err: unknown): number {
  if (err instanceof HttpError) { return err.status; }
  switch ((err as NodeJS.ErrnoException)?.code) {
    case 'ENOENT': return 404;
    case 'EEXIST': case 'ENOTEMPTY': return 409;
    case 'EACCES': case 'EPERM': case 'EBUSY': return 403;
    case 'EISDIR': case 'ENOTDIR': case 'EINVAL': return 400;
    default: return 500;
  }
}

export function userDataDir(): string {
  const base = process.platform === 'win32'
    ? (process.env.APPDATA ?? join(homedir(), 'AppData', 'Roaming'))
    : (process.env.XDG_CONFIG_HOME ?? join(homedir(), '.config'));
  return join(base, 'CodeDesignerStudio');
}

export interface Entry {
  name: string;
  path: string;
  type: 'file' | 'directory';
  size: number;
  mtime: number;
}

/** Folders first, then by name, case-insensitively and with numbers in order (file2 before file10). */
export function sortEntries(entries: Entry[]): Entry[] {
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  return entries.sort((a, b) => (a.type === b.type ? collator.compare(a.name, b.name) : a.type === 'directory' ? -1 : 1));
}

async function listFolder(path: string): Promise<Entry[]> {
  const dirents = await readdir(path, { withFileTypes: true });
  const entries = await Promise.all(dirents.map(async d => {
    const full = join(path, d.name);
    try {
      // Follows links, so a link to a folder lists as a folder.
      const s = await stat(full);
      return { name: d.name, path: full, type: s.isDirectory() ? 'directory' : 'file', size: s.size, mtime: s.mtimeMs } as Entry;
    } catch {
      return null; // A broken link or a file gone meanwhile.
    }
  }));
  return sortEntries(entries.filter((e): e is Entry => e !== null));
}

/** Every file under root, relative, skipping excluded folder names; stops at `max`. */
export async function listFiles(root: string, excludes: string[], max = MAX_LISTED_FILES): Promise<{ files: string[]; truncated: boolean }> {
  const files: string[] = [];
  const skip = new Set(excludes);
  const queue = [root];
  while (queue.length && files.length < max) {
    const dir = queue.shift()!;
    let dirents;
    try { dirents = await readdir(dir, { withFileTypes: true }); } catch { continue; }
    for (const d of dirents) {
      if (skip.has(d.name)) { continue; }
      const full = join(dir, d.name);
      if (d.isDirectory()) { queue.push(full); }
      else if (d.isFile()) {
        files.push(relative(root, full).split(sep).join('/'));
        if (files.length >= max) { break; }
      }
    }
  }
  return { files, truncated: queue.length > 0 || files.length >= max };
}

interface Drive { path: string; label: string; kind: 'fixed' | 'removable' | 'network' | 'cd' | 'other' }

let drives: Promise<Drive[]> | null = null;

/** Windows drives with their volume names (asked of Windows once; the letters alone if that fails). */
function listDrives(): Promise<Drive[]> {
  if (process.platform !== 'win32') { return Promise.resolve([{ path: '/', label: '', kind: 'fixed' }]); }
  const letters = (): Drive[] => 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('').map(l => `${l}:\\`).filter(existsSync).map(path => ({ path, label: '', kind: 'other' }));
  if (drives) { return drives; }
  // Drives come and go (USB sticks); ask again after a minute.
  setTimeout(() => { drives = null; }, 60_000).unref();
  drives = new Promise<Drive[]>(done => {
    execFile('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
      'Get-CimInstance Win32_LogicalDisk | Select-Object DeviceID,VolumeName,DriveType | ConvertTo-Json -Compress'],
    { windowsHide: true, timeout: 8000 }, (err, stdout) => {
      if (err) { done(letters()); return; }
      try {
        const raw = JSON.parse(stdout) as unknown;
        const rows = (Array.isArray(raw) ? raw : [raw]) as Array<{ DeviceID?: string; VolumeName?: string | null; DriveType?: number }>;
        const kinds: Record<number, Drive['kind']> = { 2: 'removable', 3: 'fixed', 4: 'network', 5: 'cd' };
        done(rows.filter(r => r.DeviceID).map(r => ({ path: `${r.DeviceID}\\`, label: r.VolumeName ?? '', kind: kinds[r.DriveType ?? 0] ?? 'other' })));
      } catch { done(letters()); }
    });
  });
  return drives;
}

/** The file dialog's side bar: the user's folders that exist (Desktop may live in OneDrive), and the drives. */
async function places(): Promise<{ places: Array<{ name: string; path: string }>; drives: Drive[] }> {
  const home = homedir();
  const candidates: Array<[string, string[]]> = [
    ['Home', [home]],
    ['Desktop', [join(home, 'Desktop'), join(home, 'OneDrive', 'Desktop')]],
    ['Documents', [join(home, 'Documents'), join(home, 'OneDrive', 'Documents')]],
    ['Downloads', [join(home, 'Downloads')]],
    ['Pictures', [join(home, 'Pictures'), join(home, 'OneDrive', 'Pictures')]],
  ];
  const found = candidates.map(([name, paths]) => ({ name, path: paths.find(p => existsSync(p)) })).filter((p): p is { name: string; path: string } => !!p.path);
  return { places: found, drives: await listDrives() };
}

async function readBody(req: IncomingMessage, limit: number): Promise<Buffer> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of req) {
    size += (chunk as Buffer).length;
    if (size > limit) { throw new HttpError(413, `Files over ${limit / 1024 / 1024} MiB are not supported`); }
    chunks.push(chunk as Buffer);
  }
  return Buffer.concat(chunks);
}

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(body));
}

const IMAGE_TYPES: Record<string, string> = {
  png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', bmp: 'image/bmp',
  ico: 'image/x-icon', svg: 'image/svg+xml', avif: 'image/avif',
};

/** Handles /api/env and /api/fs/*; false when the path is not one of them. */
export async function handleFiles(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  const route = `${req.method} ${url.pathname}`;
  const q = url.searchParams;
  try {
    switch (route) {
      case 'GET /api/env': {
        const dir = userDataDir();
        await mkdir(dir, { recursive: true });
        const settingsPath = join(dir, 'settings.json');
        if (!existsSync(settingsPath)) { await writeFile(settingsPath, '{\n}\n'); }
        json(res, 200, { home: homedir(), userDataDir: dir, settingsPath, platform: process.platform, sep });
        return true;
      }
      case 'GET /api/fs/roots': {
        const roots = process.platform === 'win32'
          ? 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('').map(l => `${l}:\\`).filter(existsSync)
          : ['/'];
        json(res, 200, roots.map(path => ({ name: path, path, type: 'directory', size: 0, mtime: 0 })));
        return true;
      }
      case 'GET /api/fs/places': {
        json(res, 200, await places());
        return true;
      }
      case 'GET /api/fs/stat': {
        const path = requirePath(q.get('path'));
        const s = await stat(path);
        json(res, 200, { name: basename(path) || path, path, type: s.isDirectory() ? 'directory' : 'file', size: s.size, mtime: s.mtimeMs });
        return true;
      }
      case 'GET /api/fs/list': {
        json(res, 200, await listFolder(requirePath(q.get('path'))));
        return true;
      }
      case 'GET /api/fs/read': {
        const path = requirePath(q.get('path'));
        const s = await stat(path);
        if (s.isDirectory()) { throw new HttpError(400, `${path} is a folder`); }
        if (q.has('offset') || q.has('length')) {
          const bytes = await readRange(path, Number(q.get('offset') ?? 0), Number(q.get('length') ?? 0));
          res.writeHead(200, {
            'Content-Type': 'application/octet-stream', 'Cache-Control': 'no-store',
            'X-Mtime': String(s.mtimeMs), 'X-Size': String(s.size),
          });
          res.end(bytes);
          return true;
        }
        if (s.size > MAX_FILE_BYTES) { throw new HttpError(413, `${basename(path)} is ${(s.size / 1024 / 1024).toFixed(0)} MiB; files over 64 MiB are not opened`); }
        const ext = path.split('.').pop()?.toLowerCase() ?? '';
        res.writeHead(200, {
          'Content-Type': IMAGE_TYPES[ext] ?? 'application/octet-stream',
          'Cache-Control': 'no-store',
          'X-Mtime': String(s.mtimeMs),
          // An SVG opened as an image must not run script with our origin.
          'Content-Security-Policy': "default-src 'none'; style-src 'unsafe-inline'; img-src data:",
        });
        res.end(await readFile(path));
        return true;
      }
      case 'PUT /api/fs/write': {
        const path = requirePath(q.get('path'));
        if (q.has('offset')) {
          await writeRange(path, Number(q.get('offset')), await readBody(req, MAX_FILE_BYTES));
          json(res, 200, { mtime: (await stat(path)).mtimeMs });
          return true;
        }
        const exists = existsSync(path);
        if (!exists && q.get('create') !== '1') { throw new HttpError(404, `${path} does not exist`); }
        if (exists && q.get('overwrite') === '0') { throw new HttpError(409, `${path} already exists`); }
        await writeFile(path, await readBody(req, MAX_FILE_BYTES));
        json(res, 200, { mtime: (await stat(path)).mtimeMs });
        return true;
      }
      case 'POST /api/fs/mkdir': {
        await mkdir(requirePath(q.get('path')), { recursive: false });
        json(res, 200, {});
        return true;
      }
      case 'POST /api/fs/rename': {
        const from = requirePath(q.get('from'), 'from');
        const to = requirePath(q.get('to'), 'to');
        // Renaming only the case (file.txt → File.txt) is the same path on Windows.
        if (existsSync(to) && from.toLowerCase() !== to.toLowerCase() && q.get('overwrite') !== '1') {
          throw new HttpError(409, `${basename(to)} already exists`);
        }
        await rename(from, to);
        json(res, 200, {});
        return true;
      }
      case 'POST /api/fs/delete': {
        const path = requirePath(q.get('path'));
        if (resolve(path) === resolve(path, '..')) { throw new HttpError(400, 'A drive root cannot be deleted'); }
        await rm(path, { recursive: true });
        json(res, 200, {});
        return true;
      }
      case 'GET /api/fs/files': {
        const root = requirePath(q.get('root'), 'root');
        const exclude = q.get('exclude');
        json(res, 200, await listFiles(root, exclude === null ? DEFAULT_EXCLUDES : exclude.split(',').filter(Boolean)));
        return true;
      }
      default:
        return false;
    }
  } catch (err) {
    const status = statusFor(err);
    if (status === 500) { console.error(route, err); }
    json(res, status, { error: err instanceof Error ? err.message : String(err), code: (err as NodeJS.ErrnoException)?.code });
    return true;
  }
}

/** Streams changes under a folder to one socket, batched every 100 ms, until it closes. */
export function attachWatcher(socket: WebSocket, path: string | null): void {
  let root: string;
  try { root = requirePath(path); } catch { socket.close(); return; }
  const pending = new Map<string, string>();
  let timer: NodeJS.Timeout | null = null;
  let watcher: FSWatcher;
  try {
    watcher = watch(root, { recursive: true }, (kind, file) => {
      if (!file) { return; }
      pending.set(join(root, file.toString()), kind);
      timer ??= setTimeout(() => {
        timer = null;
        const changes = [...pending].map(([p, k]) => ({ path: p, kind: k }));
        pending.clear();
        if (socket.readyState === socket.OPEN) { socket.send(JSON.stringify({ changes })); }
      }, 100);
    });
  } catch {
    socket.close();
    return;
  }
  watcher.on('error', () => socket.close());
  socket.on('close', () => { watcher.close(); if (timer) { clearTimeout(timer); } });
}
