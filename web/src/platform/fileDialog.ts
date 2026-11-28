// File and folder dialogs: a modal file browser (workbench/FileDialog.tsx) with places and drives, a path bar,
// the folder's files with sizes and dates, file-type filters and, when saving, a file name. A browser page cannot
// show the native dialog, so the server lists the disk. Each kind of dialog reopens where it was last used.

import { signal } from '../base/signals';
import { loadJson, saveJson } from '../base/storage';

export interface FileFilter {
  label: string;
  /** Without dots; empty for all files. */
  extensions: string[];
}

export interface FileDialogOptions {
  title: string;
  /** Pick a folder (otherwise a file). */
  folders?: boolean;
  /** Saving: the file need not exist; asks before replacing one that does. */
  save?: boolean;
  /** Where to start: a folder, or a file (its folder opens with it selected; saving, its name is suggested). */
  defaultPath?: string;
  /** File types to show; "All files" is always added. Saving adds the first filter's extension to a bare name. */
  filters?: FileFilter[];
  /** The primary button's label (Open, Save, Select Folder by default). */
  submitLabel?: string;
  /** Dialogs with the same key reopen in the same folder (default: by kind: open, save or folder). */
  key?: string;
}

export interface FileDialogRequest extends FileDialogOptions {
  resolve: (path: string | undefined) => void;
}

export const fileDialog = signal<FileDialogRequest | null>(null);

const remembered = loadJson<Record<string, string>>('fileDialog', {});

export function dialogKey(options: FileDialogOptions): string {
  return options.key ?? (options.folders ? 'folder' : options.save ? 'save' : 'open');
}

/** The folder a kind of dialog was last used in. */
export function rememberedFolder(key: string): string | undefined {
  return remembered[key];
}

export function rememberFolder(key: string, folder: string): void {
  remembered[key] = folder;
  saveJson('fileDialog', remembered);
}

/** Shows a file or folder dialog; resolves with the chosen path, or undefined when cancelled. */
export function showFileDialog(options: FileDialogOptions): Promise<string | undefined> {
  return new Promise(resolve => {
    fileDialog()?.resolve(undefined);
    const request: FileDialogRequest = {
      ...options,
      resolve: path => {
        if (fileDialog() === request) { fileDialog.set(null); }
        resolve(path);
      },
    };
    fileDialog.set(request);
  });
}

/** The extension of a file name, lower case, without the dot. */
export function extensionOf(name: string): string {
  return (/\.([^.\\/]+)$/.exec(name)?.[1] ?? '').toLowerCase();
}

/** Whether a file shows under a filter (folders always do). */
export function matchesFilter(name: string, filter: FileFilter): boolean {
  return filter.extensions.length === 0 || filter.extensions.includes(extensionOf(name));
}

/** Where Save puts a typed name: a full path as typed, else in the folder; a bare name gets the first filter's extension. */
export function saveTarget(folder: string, typed: string, filters: FileFilter[] | undefined): string {
  const name = typed.trim();
  const sep = folder.includes('\\') ? '\\' : '/';
  let target = /^[a-z]:[\\/]|^[\\/]/i.test(name) ? name : `${folder.replace(/[\\/]+$/, '')}${sep}${name}`;
  const ext = filters?.[0]?.extensions[0];
  if (ext && !/\.[^.\\/]+$/.test(name)) { target += `.${ext}`; }
  return target;
}

export function formatSize(n: number): string {
  if (n < 1024) { return `${n} B`; }
  if (n < 1024 * 1024) { return `${(n / 1024).toFixed(1)} KB`; }
  if (n < 1024 * 1024 * 1024) { return `${(n / 1024 / 1024).toFixed(1)} MB`; }
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}
