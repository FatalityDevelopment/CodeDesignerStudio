// Open files and their text models, as VS Code's text file service: one Monaco model per file however many
// editors show it, dirty tracking against the last save, save (with VS Code's on-save options and its "file is
// newer" check), save as, revert, auto save, and reloading files changed on disk when they have no unsaved
// changes. Binary files are kept as bytes for the hex view.

import { signal } from '../../base/signals';
import type { Disposable } from '../../base/disposable';
import { decodeText, detectEncoding, encodeText, isBinary, type Encoding } from '../../base/encoding';
import { getSetting } from '../../platform/configuration';
import { showMessageBox } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { basename, fs, type FileChange } from '../../platform/fileSystem';
import { error, warn } from '../../platform/notifications';
import { editorKey, type EditorInput } from '../../workbench/editors';
import * as editors from '../../workbench/editorService';
import { onDidChangeFiles, watchFileFolder, workspaceFolder } from './workspace';
import type * as Monaco from 'monaco-editor';

export type MonacoApi = typeof Monaco;

let monacoLoad: Promise<MonacoApi> | null = null;

/** Loads Monaco (once); everything that needs a model waits for it. */
export function loadMonaco(): Promise<MonacoApi> {
  monacoLoad ??= import('./monaco').then(m => m.monaco);
  return monacoLoad;
}

export const FILE_EDITOR = 'file';

export interface TextFile {
  resource: string;
  model: Monaco.editor.ITextModel;
  /** The model's alternative version id when it matched the file (load, save, revert). */
  savedVersion: number;
  mtime: number;
  encoding: Encoding;
  dirty: boolean;
  /** Changed on disk while it had unsaved changes. */
  conflict: boolean;
}

export type FileState =
  | { status: 'loading' }
  | { status: 'text'; file: TextFile }
  | { status: 'binary'; bytes: Uint8Array; mtime: number }
  | { status: 'error'; message: string };

const states = signal<Map<string, FileState>>(new Map());
const watches = new Map<string, Disposable>();
const pending = new Map<string, Promise<FileState>>();
const autoSaveTimers = new Map<string, ReturnType<typeof setTimeout>>();

export function fileState(resource: string): FileState | undefined {
  return states().get(resource);
}

function setState(resource: string, state: FileState | null): void {
  states.update(map => {
    const next = new Map(map);
    if (state) { next.set(resource, state); } else { next.delete(resource); }
    return next;
  });
}

export function isUntitled(resource: string): boolean {
  return resource.startsWith('untitled:');
}

export function fileInput(path: string): EditorInput {
  return { typeId: FILE_EDITOR, resource: path, title: basename(path), icon: iconFor(path), description: describe(path) };
}

/** The breadcrumbs / tooltip: the path relative to the workspace folder, separated as breadcrumbs. */
function describe(path: string): string {
  const folder = workspaceFolder();
  const parts = (folder && path.toLowerCase().startsWith(folder.toLowerCase())
    ? [basename(folder), ...path.slice(folder.length).split(/[\\/]/).filter(Boolean)]
    : path.split(/[\\/]/).filter(Boolean));
  return parts.join(' › ');
}

const ICONS: Record<string, string> = {
  md: 'markdown', json: 'json', ts: 'file-code', tsx: 'file-code', js: 'file-code', jsx: 'file-code', rs: 'file-code',
  cs: 'file-code', c: 'file-code', cpp: 'file-code', h: 'file-code', hpp: 'file-code', py: 'file-code', css: 'file-code',
  html: 'file-code', xml: 'file-code', yml: 'file-code', yaml: 'file-code', toml: 'file-code', sh: 'terminal',
  ps1: 'terminal-powershell', bat: 'terminal-cmd', cmd: 'terminal-cmd', png: 'file-media', jpg: 'file-media',
  jpeg: 'file-media', gif: 'file-media', svg: 'file-media', bmp: 'file-media', webp: 'file-media', ico: 'file-media',
  bin: 'file-binary', elf: 'file-binary', iso: 'file-binary', exe: 'file-binary', dll: 'file-binary', zip: 'file-zip',
  pdf: 'file-pdf',
};

export function iconFor(path: string): string {
  const ext = basename(path).split('.').pop()?.toLowerCase() ?? '';
  return ICONS[ext] ?? 'file';
}

export const IMAGE_EXTENSIONS = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'svg', 'avif']);

/** Monaco's language for a file name: by file name, then extension; plain text otherwise. */
export function languageFor(monaco: MonacoApi, path: string): string {
  const name = basename(path).toLowerCase();
  const languages = monaco.languages.getLanguages();
  const byName = languages.find(l => l.filenames?.some(f => f.toLowerCase() === name));
  if (byName) { return byName.id; }
  const dot = name.lastIndexOf('.');
  const ext = dot >= 0 ? name.slice(dot) : '';
  return languages.find(l => l.extensions?.some(e => e.toLowerCase() === ext))?.id ?? 'plaintext';
}

function modelUri(monaco: MonacoApi, resource: string): Monaco.Uri {
  return isUntitled(resource) ? monaco.Uri.parse(resource) : monaco.Uri.file(resource);
}

function applyIndentation(model: Monaco.editor.ITextModel): void {
  const tabSize = getSetting<number>('editor.tabSize');
  const insertSpaces = getSetting<boolean>('editor.insertSpaces');
  if (getSetting<boolean>('editor.detectIndentation')) { model.detectIndentation(insertSpaces, tabSize); }
  else { model.updateOptions({ tabSize, insertSpaces }); }
}

function track(file: TextFile): void {
  file.model.onDidChangeContent(() => {
    const dirty = file.model.getAlternativeVersionId() !== file.savedVersion;
    if (dirty !== file.dirty) {
      file.dirty = dirty;
      editors.setDirtyByKey(editorKey({ typeId: FILE_EDITOR, resource: file.resource }), dirty);
      setState(file.resource, { status: 'text', file });
    }
    if (dirty && getSetting<string>('files.autoSave') === 'afterDelay' && !isUntitled(file.resource)) {
      clearTimeout(autoSaveTimers.get(file.resource));
      autoSaveTimers.set(file.resource, setTimeout(() => { void saveFile(file.resource); }, getSetting<number>('files.autoSaveDelay')));
    }
  });
}

let untitledCount = 0;

/** A new untitled text editor's resource. */
export function newUntitledResource(): string {
  untitledCount++;
  return `untitled:Untitled-${untitledCount}`;
}

/** Loads a file (or makes an untitled model); concurrent calls share one load. */
export function loadFile(resource: string, options: { asText?: boolean } = {}): Promise<FileState> {
  const existing = states().get(resource);
  if (existing && existing.status !== 'error' && !(options.asText && existing.status === 'binary')) { return Promise.resolve(existing); }
  const inflight = pending.get(resource);
  if (inflight && !options.asText) { return inflight; }
  const load = (async (): Promise<FileState> => {
    setState(resource, { status: 'loading' });
    try {
      const monaco = await loadMonaco();
      let text = '';
      let mtime = 0;
      let encoding: Encoding = 'utf8';
      if (!isUntitled(resource)) {
        const read = await fs.read(resource);
        mtime = read.mtime;
        if (!options.asText && isBinary(read.bytes)) {
          const state: FileState = { status: 'binary', bytes: read.bytes, mtime };
          setState(resource, state);
          return state;
        }
        encoding = detectEncoding(read.bytes);
        text = decodeText(read.bytes, encoding);
      }
      const uri = modelUri(monaco, resource);
      monaco.editor.getModel(uri)?.dispose();
      const model = monaco.editor.createModel(text, isUntitled(resource) ? 'plaintext' : languageFor(monaco, resource), uri);
      const eolSetting = getSetting<string>('files.eol');
      if (!text && eolSetting !== 'auto') { model.setEOL(eolSetting === '\n' ? monaco.editor.EndOfLineSequence.LF : monaco.editor.EndOfLineSequence.CRLF); }
      else if (!text) { model.setEOL(navigator.userAgent.includes('Windows') ? monaco.editor.EndOfLineSequence.CRLF : monaco.editor.EndOfLineSequence.LF); }
      applyIndentation(model);
      const file: TextFile = { resource, model, savedVersion: model.getAlternativeVersionId(), mtime, encoding, dirty: false, conflict: false };
      track(file);
      if (!watches.has(resource)) { watches.set(resource, watchFileFolder(resource)); }
      const state: FileState = { status: 'text', file };
      setState(resource, state);
      return state;
    } catch (err) {
      const state: FileState = { status: 'error', message: err instanceof Error ? err.message : String(err) };
      setState(resource, state);
      return state;
    } finally {
      pending.delete(resource);
    }
  })();
  pending.set(resource, load);
  return load;
}

function textFile(resource: string): TextFile | undefined {
  const s = states().get(resource);
  return s?.status === 'text' ? s.file : undefined;
}

/** VS Code's on-save edits: trim trailing whitespace, insert a final newline (undoable, as edits). */
async function participate(file: TextFile): Promise<void> {
  const monaco = await loadMonaco();
  const model = file.model;
  const edits: Monaco.editor.IIdentifiedSingleEditOperation[] = [];
  if (getSetting<boolean>('files.trimTrailingWhitespace')) {
    for (let line = 1; line <= model.getLineCount(); line++) {
      const text = model.getLineContent(line);
      const trimmed = text.replace(/\s+$/, '');
      if (trimmed.length !== text.length) {
        edits.push({ range: new monaco.Range(line, trimmed.length + 1, line, text.length + 1), text: '' });
      }
    }
  }
  if (getSetting<boolean>('files.insertFinalNewline')) {
    const last = model.getLineCount();
    if (model.getLineContent(last).length > 0) {
      const end = model.getLineMaxColumn(last);
      edits.push({ range: new monaco.Range(last, end, last, end), text: model.getEOL() });
    }
  }
  if (edits.length) { model.pushEditOperations([], edits, () => null); }
}

/** Saves a file; untitled ones go through Save As. False when cancelled or failed. */
export async function saveFile(resource: string): Promise<boolean> {
  clearTimeout(autoSaveTimers.get(resource));
  const file = textFile(resource);
  if (!file) { return true; }
  if (isUntitled(resource)) { return saveFileAs(resource); }
  try {
    // VS Code's save conflict: the file changed on disk since it was loaded or saved.
    const current = await fs.stat(resource).catch(() => null);
    if (current && file.mtime && current.mtime > file.mtime + 1) {
      const choice = await showMessageBox({
        type: 'warning',
        message: `Failed to save '${basename(resource)}': The content of the file is newer.`,
        detail: 'Overwrite it with your changes, or revert to the version on disk?',
        buttons: ['Overwrite', 'Revert', 'Cancel'],
        cancelId: 2,
      });
      if (choice === 2) { return false; }
      if (choice === 1) { await revertFile(resource); return true; }
    }
    await participate(file);
    const { mtime } = await fs.write(resource, encodeText(file.model.getValue(), file.encoding), { create: true });
    markSaved(file, mtime);
    return true;
  } catch (err) {
    error(`Failed to save '${basename(resource)}': ${err instanceof Error ? err.message : String(err)}`);
    return false;
  }
}

function markSaved(file: TextFile, mtime: number): void {
  file.savedVersion = file.model.getAlternativeVersionId();
  file.mtime = mtime;
  file.conflict = false;
  if (file.dirty) {
    file.dirty = false;
    editors.setDirtyByKey(editorKey({ typeId: FILE_EDITOR, resource: file.resource }), false);
  }
  setState(file.resource, { status: 'text', file });
}

/** Saves under a new name; the editors showing it then show the new file. */
export async function saveFileAs(resource: string, target?: string): Promise<boolean> {
  const file = textFile(resource);
  if (!file) { return false; }
  const folder = workspaceFolder();
  const suggested = isUntitled(resource)
    ? (folder ? `${folder}${folder.includes('\\') ? '\\' : '/'}${resource.slice('untitled:'.length)}.txt` : undefined)
    : resource;
  const path = target ?? await showFileDialog({ title: 'Save As', save: true, defaultPath: suggested });
  if (!path) { return false; }
  if (path !== resource && !isUntitled(path)) {
    const exists = await fs.stat(path).then(() => true, () => false);
    if (exists && (await showMessageBox({
      type: 'warning', message: `'${basename(path)}' already exists. Do you want to replace it?`,
      detail: 'A file with the same name already exists. Replacing it will overwrite its current contents.',
      buttons: ['Replace', 'Cancel'], cancelId: 1,
    })) !== 0) { return false; }
  }
  try {
    await participate(file);
    const text = file.model.getValue();
    await fs.write(path, encodeText(text, file.encoding), { create: true });
    if (path === resource) { markSaved(file, (await fs.stat(path)).mtime); return true; }
    // The new file opens in place of the old editors; the old one goes back to its saved state.
    await loadFile(path);
    const oldKey = editorKey({ typeId: FILE_EDITOR, resource });
    if (isUntitled(resource)) { disposeFile(resource); } else { await revertFile(resource); }
    editors.replaceInput(oldKey, fileInput(path));
    return true;
  } catch (err) {
    error(`Failed to save '${basename(path)}': ${err instanceof Error ? err.message : String(err)}`);
    return false;
  }
}

/** Replaces a model's text, keeping it undoable. */
function replaceText(model: Monaco.editor.ITextModel, text: string): void {
  if (model.getValue() === text) { return; }
  model.pushEditOperations([], [{ range: model.getFullModelRange(), text }], () => null);
}

/** Drops unsaved changes: the file's content on disk again (an untitled file empties). */
export async function revertFile(resource: string): Promise<void> {
  const file = textFile(resource);
  if (!file) { return; }
  if (isUntitled(resource)) { replaceText(file.model, ''); markSaved(file, 0); return; }
  try {
    const read = await fs.read(resource);
    replaceText(file.model, decodeText(read.bytes));
    markSaved(file, read.mtime);
  } catch (err) {
    error(`Failed to revert '${basename(resource)}': ${err instanceof Error ? err.message : String(err)}`);
  }
}

/**
 * A file was renamed or moved on disk: its model moves to the new path. Unsaved changes come along (the new file
 * opens with them, dirty).
 */
export async function moveFile(from: string, to: string): Promise<void> {
  const s = states().get(from);
  if (s?.status !== 'text') { disposeFile(from); return; }
  const text = s.file.dirty ? s.file.model.getValue() : null;
  disposeFile(from);
  const loaded = await loadFile(to);
  if (text !== null && loaded.status === 'text') { replaceText(loaded.file.model, text); }
}

export async function saveAll(): Promise<void> {
  for (const [resource, s] of states()) {
    if (s.status === 'text' && s.file.dirty) { await saveFile(resource); }
  }
}

function disposeFile(resource: string): void {
  const s = states().get(resource);
  if (s?.status === 'text') { s.file.model.dispose(); }
  watches.get(resource)?.dispose();
  watches.delete(resource);
  clearTimeout(autoSaveTimers.get(resource));
  setState(resource, null);
}

/** Frees models no editor shows any more (dirty ones stay: their changes are kept until saved or reverted). */
export function collectUnused(): void {
  const open = new Set(editors.openInputs().map(i => i.resource));
  for (const [resource, s] of states()) {
    if (open.has(resource)) { continue; }
    if (s.status === 'text' && s.file.dirty) { continue; }
    if (s.status === 'loading') { continue; }
    disposeFile(resource);
  }
}

/** Files changed on disk: reload the clean ones, flag the dirty ones; deleted files' editors close if clean. */
export async function handleFileChanges(changes: FileChange[]): Promise<void> {
  const changed = new Set(changes.map(c => c.path.toLowerCase()));
  for (const [resource, s] of states()) {
    if (!changed.has(resource.toLowerCase()) || isUntitled(resource)) { continue; }
    const stat = await fs.stat(resource).catch(() => null);
    if (s.status === 'binary') {
      if (stat && stat.mtime !== s.mtime) { setState(resource, null); void loadFile(resource); }
      continue;
    }
    if (s.status !== 'text') { continue; }
    const file = s.file;
    if (!stat) {
      // Deleted: VS Code keeps a dirty editor open (marked deleted); a clean one closes.
      if (!file.dirty) { editors.closeEditorsShowing(editorKey({ typeId: FILE_EDITOR, resource })); }
      continue;
    }
    if (stat.mtime <= file.mtime + 1) { continue; }
    if (file.dirty) {
      if (!file.conflict) {
        file.conflict = true;
        warn(`'${basename(resource)}' changed on disk while it has unsaved changes. Saving will ask whether to overwrite it.`);
      }
      continue;
    }
    try {
      const read = await fs.read(resource);
      replaceText(file.model, decodeText(read.bytes, file.encoding));
      markSaved(file, read.mtime);
    } catch { /* gone again */ }
  }
}

/** Starts following file changes and freeing unused models. */
export function startTextFiles(): void {
  onDidChangeFiles(changes => { void handleFileChanges(changes); });
}

/** Saves dirty files when the window or an editor loses focus (files.autoSave = onFocusChange). */
export function saveOnFocusChange(resource: string): void {
  if (getSetting<string>('files.autoSave') !== 'onFocusChange' || isUntitled(resource)) { return; }
  const file = textFile(resource);
  if (file?.dirty) { void saveFile(resource); }
}

export function anyDirty(): boolean {
  for (const s of states().values()) { if (s.status === 'text' && s.file.dirty) { return true; } }
  return false;
}
