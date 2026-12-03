// Media browsers: what reads a console's save media from the outside — a memory card image or folder, a hard disk
// image — so the AI's media tools (contrib/uiControl/deviceTools.ts) can list what is on them, take files off them
// and put saves on them. Console packs register them (the PS2 pack: memory cards and APA/PFS hard disks); the
// tools wake packs with the `onMediaBrowse` activation event before looking.

import { toDisposable, type Disposable } from '../base/disposable';

/** One thing inside a medium: a save, a file, a folder, a partition. */
export interface MediaEntry {
  name: string;
  kind: 'save' | 'file' | 'folder' | 'partition';
  /** Bytes (a save's: on the medium). */
  size?: number;
  modified?: Date;
  /** A title or note shown after the name ("SOCOM II: U.S. Navy SEALs", "PFS, 128 MB"). */
  detail?: string;
}

export interface MediaListing {
  /** What was listed: the medium, or a folder in it. */
  title: string;
  entries: MediaEntry[];
  /** Free space and other facts about the medium. */
  notes?: string[];
}

export interface MediaBrowser {
  id: string;
  /** "PS2 memory card", "PS2 hard disk". */
  name: string;
  /** Whether it reads this file or folder. */
  accepts(path: string, type: 'file' | 'directory'): boolean | Promise<boolean>;
  /** What is at `inner` (a path inside the medium, [] for its top). */
  list(path: string, inner: string[]): Promise<MediaListing>;
  /** A file's bytes, or a save as one file (a .psu); `name` is the file name to give it. */
  read(path: string, inner: string[]): Promise<{ bytes: Uint8Array; name: string }>;
  /** Puts a save file (any format the console's saves come in) on the medium; answers its name there. */
  importSave?(path: string, bytes: Uint8Array, options: { overwrite: boolean }): Promise<string>;
  /** Deletes a save from the medium. */
  deleteSave?(path: string, save: string): Promise<void>;
  /** Opens the medium in its editor. */
  open?(path: string): void;
}

const browsers: MediaBrowser[] = [];

export function registerMediaBrowser(browser: MediaBrowser): Disposable {
  browsers.push(browser);
  return toDisposable(() => {
    const i = browsers.indexOf(browser);
    if (i >= 0) { browsers.splice(i, 1); }
  });
}

/** The browser that reads `path`, or undefined. */
export async function mediaBrowserFor(path: string, type: 'file' | 'directory'): Promise<MediaBrowser | undefined> {
  for (const b of browsers) {
    if (await b.accepts(path, type)) { return b; }
  }
  return undefined;
}

/** Every browser's name (for an error that says what can be read). */
export function mediaBrowserNames(): string[] {
  return browsers.map(b => b.name);
}
