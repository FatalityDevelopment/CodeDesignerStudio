// The file system, through the local server's /api/fs routes (server/src/files.ts). Paths are absolute host
// paths; on Windows they use backslashes, as the server returns them.

import { toDisposable, type Disposable } from '../base/disposable';

export interface FileEntry {
  name: string;
  path: string;
  type: 'file' | 'directory';
  size: number;
  mtime: number;
}

export interface Places {
  places: Array<{ name: string; path: string }>;
  drives: Array<{ path: string; label: string; kind: 'fixed' | 'removable' | 'network' | 'cd' | 'other' }>;
}

export interface Environment {
  home: string;
  userDataDir: string;
  settingsPath: string;
  platform: string;
  sep: string;
}

export class FileSystemError extends Error {
  readonly status: number;
  readonly code?: string;
  constructor(status: number, message: string, code?: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

async function call(method: string, route: string, params: Record<string, string>, body?: BodyInit): Promise<Response> {
  let res: Response;
  try {
    res = await fetch(`/api/fs/${route}?${new URLSearchParams(params)}`, { method, body });
  } catch {
    throw new FileSystemError(0, 'The Code Designer server is not running (npm start in server/).');
  }
  if (!res.ok) {
    const detail = await res.json().catch(() => ({})) as { error?: string; code?: string };
    throw new FileSystemError(res.status, detail.error ?? `${route} failed (${res.status})`, detail.code);
  }
  return res;
}

let env: Promise<Environment> | null = null;

/** Where the user's home and settings are; asked once. */
export function environment(): Promise<Environment> {
  env ??= fetch('/api/env').then(r => {
    if (!r.ok) { throw new FileSystemError(r.status, 'The Code Designer server did not answer'); }
    return r.json() as Promise<Environment>;
  }).catch(err => { env = null; throw err; });
  return env;
}

export const fs = {
  roots: async (): Promise<FileEntry[]> => (await fetch('/api/fs/roots')).json(),
  /** The file dialog's side bar: Home, Desktop, Documents... and the drives with their names. */
  places: async (): Promise<Places> => (await call('GET', 'places', {})).json(),
  stat: async (path: string): Promise<FileEntry> => (await call('GET', 'stat', { path })).json(),
  list: async (path: string): Promise<FileEntry[]> => (await call('GET', 'list', { path })).json(),
  read: async (path: string): Promise<{ bytes: Uint8Array; mtime: number }> => {
    const res = await call('GET', 'read', { path });
    return { bytes: new Uint8Array(await res.arrayBuffer()), mtime: Number(res.headers.get('X-Mtime') ?? 0) };
  },
  /** Up to `length` bytes from `offset` (fewer past the end), and the file's size: for images too big to read whole. */
  readRange: async (path: string, offset: number, length: number): Promise<{ bytes: Uint8Array; size: number }> => {
    const res = await call('GET', 'read', { path, offset: String(offset), length: String(length) });
    return { bytes: new Uint8Array(await res.arrayBuffer()), size: Number(res.headers.get('X-Size') ?? 0) };
  },
  /** Writes `bytes` over an existing file from `offset`, leaving the rest as it is. */
  writeRange: async (path: string, offset: number, bytes: Uint8Array): Promise<{ mtime: number }> =>
    (await call('PUT', 'write', { path, offset: String(offset) }, bytes as BodyInit)).json(),
  /** Writes a file; `create` allows a new one, `overwrite: false` refuses an existing one. */
  write: async (path: string, bytes: Uint8Array, options: { create?: boolean; overwrite?: boolean } = {}): Promise<{ mtime: number }> =>
    (await call('PUT', 'write', {
      path, create: options.create ? '1' : '0', overwrite: options.overwrite === false ? '0' : '1',
    }, bytes as BodyInit)).json(),
  mkdir: async (path: string): Promise<void> => { await call('POST', 'mkdir', { path }); },
  rename: async (from: string, to: string, overwrite = false): Promise<void> => { await call('POST', 'rename', { from, to, overwrite: overwrite ? '1' : '0' }); },
  delete: async (path: string): Promise<void> => { await call('POST', 'delete', { path }); },
  files: async (root: string, exclude: string[]): Promise<{ files: string[]; truncated: boolean }> =>
    (await call('GET', 'files', { root, exclude: exclude.join(',') })).json(),
  /** A URL the browser can load the file from (images in previews). */
  url: (path: string): string => `/api/fs/read?${new URLSearchParams({ path })}`,
};

export interface FileChange { path: string; kind: string }

/** Calls `listener` with batches of changes under `folder` until disposed; reconnects if the socket drops. */
export function watchFolder(folder: string, listener: (changes: FileChange[]) => void): Disposable {
  let socket: WebSocket | null = null;
  let disposed = false;
  let retry: ReturnType<typeof setTimeout> | undefined;
  const open = () => {
    const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
    socket = new WebSocket(`${scheme}://${location.host}/api/fs/watch?${new URLSearchParams({ path: folder })}`);
    socket.onmessage = e => listener((JSON.parse(String(e.data)) as { changes: FileChange[] }).changes);
    socket.onclose = () => { if (!disposed) { retry = setTimeout(open, 2000); } };
  };
  open();
  return toDisposable(() => { disposed = true; clearTimeout(retry); socket?.close(); });
}

// Path helpers that follow the host's separator (backslash paths are Windows).

export function separatorOf(path: string): string {
  return path.includes('\\') || /^[a-zA-Z]:/.test(path) ? '\\' : '/';
}

export function basename(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, '');
  const at = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'));
  return at < 0 ? trimmed : trimmed.slice(at + 1) || trimmed;
}

/** The parent folder; a root (`C:\`, `/`) is its own parent. */
export function dirname(path: string): string {
  const sep = separatorOf(path);
  const trimmed = path.length > 1 && !/^[a-zA-Z]:\\$/.test(path) ? path.replace(/[\\/]+$/, '') : path;
  const at = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'));
  if (at < 0) { return trimmed; }
  const parent = trimmed.slice(0, at);
  if (/^[a-zA-Z]:$/.test(parent)) { return `${parent}\\`; }
  return parent || sep;
}

export function joinPath(folder: string, ...parts: string[]): string {
  const sep = separatorOf(folder);
  return [folder.replace(/[\\/]+$/, ''), ...parts.map(p => p.replace(/[\\/]/g, sep))].join(sep);
}

export function extname(path: string): string {
  const name = basename(path);
  const at = name.lastIndexOf('.');
  return at > 0 ? name.slice(at + 1).toLowerCase() : '';
}

/** Whether `path` is `folder` or inside it (case-insensitively for Windows paths). */
export function isInside(path: string, folder: string): boolean {
  const norm = (p: string) => (separatorOf(p) === '\\' ? p.toLowerCase() : p).replace(/[\\/]+$/, '');
  const p = norm(path), f = norm(folder);
  return p === f || p.startsWith(f + separatorOf(folder));
}

/** `path` relative to `folder` with forward slashes, or the path itself when outside. */
export function relativePath(path: string, folder: string): string {
  if (!isInside(path, folder)) { return path; }
  return path.slice(folder.replace(/[\\/]+$/, '').length + 1).replace(/\\/g, '/');
}

/** Resolves `.` and `..` in a relative path against a folder. */
export function resolvePath(folder: string, relative: string): string {
  const sep = separatorOf(folder);
  const parts = folder.replace(/[\\/]+$/, '').split(/[\\/]/);
  for (const part of relative.split(/[\\/]/)) {
    if (part === '..') { if (parts.length > 1) { parts.pop(); } }
    else if (part && part !== '.') { parts.push(part); }
  }
  const joined = parts.join(sep);
  return /^[a-zA-Z]:$/.test(joined) ? `${joined}\\` : joined || sep;
}
