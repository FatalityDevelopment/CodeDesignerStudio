// The open folder (VS Code's workspace folder), the file changes under it, and its file list for quick open.
// Files opened from outside the folder have their own folders watched while they are open.

import { effect, signal, untracked } from '../../base/signals';
import { toDisposable, type Disposable } from '../../base/disposable';
import { loadJson, saveJson } from '../../base/storage';
import { getSetting } from '../../platform/configuration';
import { dirname, fs, isInside, watchFolder, type FileChange } from '../../platform/fileSystem';

export const workspaceFolder = signal<string | null>(loadJson<{ folder: string | null }>('workspace', { folder: null }).folder);

effect(() => saveJson('workspace', { folder: workspaceFolder() }));

const listeners = new Set<(changes: FileChange[]) => void>();

/** Calls `listener` with changes under the workspace folder and under watched outside folders. */
export function onDidChangeFiles(listener: (changes: FileChange[]) => void): Disposable {
  listeners.add(listener);
  return toDisposable(() => listeners.delete(listener));
}

function emit(changes: FileChange[]): void {
  for (const l of [...listeners]) { l(changes); }
}

// Quick open's file list: walked once, kept until files are added or removed.
let fileList: Promise<string[]> | null = null;
let fileListTruncated = false;

let folderWatch: Disposable | null = null;
effect(() => {
  const folder = workspaceFolder();
  folderWatch?.dispose();
  folderWatch = folder ? watchFolder(folder, changes => { invalidateFileList(changes); emit(changes); }) : null;
  untracked(() => invalidateFileList(null));
});

const outside = new Map<string, { count: number; watch: Disposable }>();

/** Watches the folder of a file outside the workspace while the returned handle lives. */
export function watchFileFolder(path: string): Disposable {
  const folder = workspaceFolder();
  if (path.startsWith('untitled:') || (folder && isInside(path, folder))) { return toDisposable(() => {}); }
  const dir = dirname(path).toLowerCase();
  const entry = outside.get(dir);
  if (entry) { entry.count++; }
  else { outside.set(dir, { count: 1, watch: watchFolder(dirname(path), emit) }); }
  return toDisposable(() => {
    const e = outside.get(dir);
    if (e && --e.count === 0) { e.watch.dispose(); outside.delete(dir); }
  });
}

export function openFolder(path: string): void {
  workspaceFolder.set(path);
}

export function closeFolder(): void {
  workspaceFolder.set(null);
}

function invalidateFileList(changes: FileChange[] | null): void {
  // fs.watch reports creations, deletions and renames as 'rename'.
  if (!changes || changes.some(c => c.kind === 'rename')) { fileList = null; }
}

/** Workspace files relative to the folder, with forward slashes. */
export function workspaceFiles(): Promise<string[]> {
  const folder = workspaceFolder();
  if (!folder) { return Promise.resolve([]); }
  fileList ??= fs.files(folder, getSetting<string[]>('files.exclude'))
    .then(r => { fileListTruncated = r.truncated; return r.files; })
    .catch(() => { fileList = null; return []; });
  return fileList;
}

export function workspaceFilesTruncated(): boolean {
  return fileListTruncated;
}
