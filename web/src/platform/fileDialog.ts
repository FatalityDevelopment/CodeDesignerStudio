// File and folder dialogs in the quick input, as VS Code's "simple file dialog": type or browse a path; Enter on
// a folder goes into it, Tab completes, `..` goes up. (A browser page cannot show the native dialog.)

import { basename, dirname, environment, fs, joinPath, separatorOf, type FileEntry } from './fileSystem';
import { quickInput, type QuickPickItem } from './quickInput';

interface Options {
  title: string;
  /** Pick a folder (otherwise a file). */
  folders?: boolean;
  /** Saving: the file need not exist. */
  save?: boolean;
  /** Where to start: a folder, or (saving) a file path. */
  defaultPath?: string;
}

const SELECT_FOLDER = '\u0000select';

function endsWithSep(value: string): boolean {
  return /[\\/]$/.test(value);
}

async function listing(folder: string): Promise<FileEntry[] | null> {
  try { return await fs.list(folder); } catch { return null; }
}

/** Shows a file or folder dialog; resolves with the chosen path, or undefined when cancelled. */
export async function showFileDialog(options: Options): Promise<string | undefined> {
  const env = await environment();
  let start = options.defaultPath ?? env.home;
  if (!options.save && !endsWithSep(start)) { start += separatorOf(start); }

  return new Promise(resolve => {
    quickInput()?.resolve?.(undefined);
    let result: string | undefined;
    quickInput.set({
      mode: 'pick',
      title: options.title,
      value: start,
      placeholder: options.folders ? 'Folder path' : 'File path',
      provide: async value => {
        if (!value.trim()) {
          return (await fs.roots()).map(r => ({ label: r.path, icon: 'root-folder', data: r }));
        }
        const folder = endsWithSep(value) ? value : dirname(value);
        const prefix = endsWithSep(value) ? '' : basename(value).toLowerCase();
        const entries = await listing(folder);
        if (!entries) { return [{ label: `${folder} cannot be read`, disabled: true, icon: 'error' }]; }
        const items: QuickPickItem[] = [];
        if (options.folders && endsWithSep(value)) {
          items.push({ label: 'Select this folder', description: value, icon: 'check', data: SELECT_FOLDER });
        }
        if (!prefix && dirname(folder) !== folder) { items.push({ label: '..', icon: 'folder', data: { type: 'directory', path: dirname(folder) } }); }
        for (const e of entries) {
          if (options.folders && e.type !== 'directory') { continue; }
          if (prefix && !e.name.toLowerCase().startsWith(prefix)) { continue; }
          items.push({ label: e.name, icon: e.type === 'directory' ? 'folder' : 'file', data: e });
        }
        return items;
      },
      complete: item => {
        const e = item.data as FileEntry | undefined;
        if (!e || typeof e !== 'object') { return ''; }
        return e.type === 'directory' ? e.path + separatorOf(e.path) : e.path;
      },
      accept: async (value, item) => {
        if (item?.data === SELECT_FOLDER) { result = value.replace(/[\\/]+$/, '') || value; return; }
        const picked = item?.data as FileEntry | undefined;
        // A highlighted entry that the typed value names (or the value is a folder being browsed).
        if (picked && typeof picked === 'object' && picked.path) {
          if (picked.type === 'directory') { return picked.path + separatorOf(picked.path); }
          result = picked.path;
          return;
        }
        const typed = value.trim();
        if (!typed) { return value; }
        try {
          const s = await fs.stat(typed);
          if (s.type === 'directory') {
            if (options.folders && !endsWithSep(typed)) { result = s.path; return; }
            return endsWithSep(typed) ? typed : typed + separatorOf(typed);
          }
          if (options.folders) { return value; }
          result = s.path;
        } catch {
          if (!options.save) { return value; }
          // Saving to a new file in a folder that exists.
          if ((await listing(dirname(typed))) === null) { return value; }
          result = endsWithSep(typed) ? joinPath(typed, 'Untitled') : typed;
        }
      },
      resolve: () => resolve(result),
    });
  });
}
