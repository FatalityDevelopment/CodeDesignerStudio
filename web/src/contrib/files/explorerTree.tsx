// The Explorer's folder view, as VS Code's: the workspace folder as a tree, folders loaded when expanded and
// refreshed as files change on disk; click opens a preview, double-click keeps it; inline rename and new
// file/folder; arrows, Enter, F2 and Delete; the right-click menu.

import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Codicon } from '../../base/Codicon';
import { effect, signal, untracked } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { executeCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { showContextMenu } from '../../platform/contextMenu';
import { folderEditorFor } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { basename, dirname, fs, isInside, joinPath, relativePath, separatorOf, type FileEntry } from '../../platform/fileSystem';
import { error } from '../../platform/notifications';
import { editorKey } from '../../workbench/editors';
import * as editors from '../../workbench/editorService';
import { openFile } from './files';
import { FILE_EDITOR, fileInput, fileState, iconFor, moveFile } from './textFiles';
import { onDidChangeFiles, workspaceFolder } from './workspace';

type Listing = FileEntry[] | { error: string };

const listings = signal<Map<string, Listing>>(new Map());
const expanded = signal<Set<string>>(new Set(loadJson<{ expanded: string[] }>('explorer', { expanded: [] }).expanded));
export const selectedPath = signal<string | null>(null);
/** The inline input: renaming an entry, or naming a new file or folder in `parent`. */
const editing = signal<{ kind: 'rename'; path: string } | { kind: 'file' | 'folder'; parent: string } | null>(null);

effect(() => saveJson('explorer', { expanded: [...expanded()] }));

function key(path: string): string {
  return separatorOf(path) === '\\' ? path.toLowerCase() : path;
}

async function load(folder: string): Promise<void> {
  let listing: Listing;
  try { listing = await fs.list(folder); } catch (err) { listing = { error: err instanceof Error ? err.message : String(err) }; }
  listings.update(m => new Map(m).set(key(folder), listing));
}

function listingOf(folder: string): Listing | undefined {
  return listings().get(key(folder));
}

function isExpanded(path: string): boolean {
  return expanded().has(key(path));
}

export function setExpanded(path: string, open: boolean): void {
  expanded.update(s => {
    const next = new Set(s);
    if (open) { next.add(key(path)); } else { next.delete(key(path)); }
    return next;
  });
  if (open && !listingOf(path)) { void load(path); }
}

export function collapseAll(): void {
  expanded.set(new Set());
}

export function refreshExplorer(): void {
  const loaded = [...listings().keys()];
  listings.set(new Map());
  const folder = workspaceFolder();
  if (folder) { void load(folder); }
  for (const k of loaded) { if (expanded().has(k)) { void load(k); } }
}

// Folders whose contents changed reload, if they were loaded.
let reloadTimer: ReturnType<typeof setTimeout> | undefined;
const toReload = new Set<string>();
onDidChangeFiles(changes => {
  for (const c of changes) { toReload.add(dirname(c.path)); }
  clearTimeout(reloadTimer);
  reloadTimer = setTimeout(() => {
    for (const folder of toReload) { if (listingOf(folder)) { void load(folder); } }
    toReload.clear();
  }, 150);
});

// A new workspace folder: its root and the folders left expanded in it load (only the folder is tracked).
effect(() => {
  const folder = workspaceFolder();
  untracked(() => {
    listings.set(new Map());
    if (folder) { void load(folder); for (const k of expanded()) { if (isInside(k, folder)) { void load(k); } } }
  });
});

interface Row { entry: FileEntry; depth: number }

function visibleRows(folder: string): Row[] {
  const rows: Row[] = [];
  const exclude = new Set(getSetting<string[]>('files.exclude'));
  const walk = (dir: string, depth: number) => {
    const listing = listingOf(dir);
    if (!listing || !Array.isArray(listing)) { return; }
    for (const entry of listing) {
      if (exclude.has(entry.name)) { continue; }
      rows.push({ entry, depth });
      if (entry.type === 'directory' && isExpanded(entry.path)) { walk(entry.path, depth + 1); }
    }
  };
  walk(folder, 0);
  return rows;
}

/** The folder new files go in: the selected folder, the selected file's folder, or the workspace folder. */
function targetFolder(): string | null {
  const folder = workspaceFolder();
  const sel = selectedPath();
  if (!folder) { return null; }
  if (!sel || !isInside(sel, folder)) { return folder; }
  const listing = listingOf(dirname(sel));
  const entry = Array.isArray(listing) ? listing.find(e => key(e.path) === key(sel)) : undefined;
  return entry?.type === 'directory' ? sel : dirname(sel);
}

export function startNewEntry(kind: 'file' | 'folder', parent = targetFolder()): void {
  if (!parent) { return; }
  const folder = workspaceFolder();
  if (folder && key(parent) !== key(folder)) { setExpanded(parent, true); }
  editing.set({ kind, parent });
}

export function startRename(path = selectedPath()): void {
  if (path) { editing.set({ kind: 'rename', path }); }
}

export async function deleteEntry(path = selectedPath()): Promise<void> {
  if (!path) { return; }
  const folder = workspaceFolder();
  if (folder && key(path) === key(folder)) { return; }
  if (getSetting<boolean>('explorer.confirmDelete')
    && !(await confirm(`Are you sure you want to permanently delete '${basename(path)}'?`, 'This action is irreversible!', 'Delete'))) {
    return;
  }
  try {
    await fs.delete(path);
    // Editors showing it (or anything inside it), previews included, close; dirty file editors stay, as in VS Code.
    for (const input of editors.openInputs()) {
      if (!input.resource.startsWith('untitled:') && isInside(input.resource, path)) {
        const s = fileState(input.resource);
        const dirtyFile = input.typeId === FILE_EDITOR && s?.status === 'text' && s.file.dirty;
        if (!dirtyFile) { editors.closeEditorsShowing(editorKey(input)); }
      }
    }
    if (selectedPath() && isInside(selectedPath()!, path)) { selectedPath.set(null); }
    await load(dirname(path));
  } catch (err) {
    error(`Failed to delete '${basename(path)}': ${err instanceof Error ? err.message : String(err)}`);
  }
}

function nameProblem(name: string, folder: string, except?: string): string | undefined {
  if (!name.trim()) { return 'A file or folder name must be provided.'; }
  if (/[\\/:*?"<>|]/.test(name)) { return `The name ${name} is not valid as a file or folder name.`; }
  const listing = listingOf(folder);
  if (Array.isArray(listing) && listing.some(e => e.name.toLowerCase() === name.toLowerCase() && e.path !== except)) {
    return `A file or folder ${name} already exists at this location. Please choose a different name.`;
  }
  return undefined;
}

async function commitEdit(name: string): Promise<void> {
  const edit = editing();
  editing.set(null);
  if (!edit || !name.trim()) { return; }
  try {
    if (edit.kind === 'rename') {
      const to = joinPath(dirname(edit.path), name.trim());
      if (to === edit.path) { return; }
      await fs.rename(edit.path, to);
      // Open editors follow the file (or the files inside a renamed folder).
      for (const input of editors.openInputs()) {
        if (input.typeId === FILE_EDITOR && isInside(input.resource, edit.path)) {
          const moved = joinPath(to, relativePath(input.resource, edit.path));
          const target = key(input.resource) === key(edit.path) ? to : moved;
          await moveFile(input.resource, target);
          editors.replaceInput(editorKey(input), fileInput(target));
        }
      }
      selectedPath.set(to);
      await load(dirname(edit.path));
    } else {
      const path = joinPath(edit.parent, name.trim());
      if (edit.kind === 'folder') { await fs.mkdir(path); }
      else { await fs.write(path, new Uint8Array(), { create: true, overwrite: false }); }
      await load(edit.parent);
      selectedPath.set(path);
      if (edit.kind === 'file') { openFile(path, { pinned: true }); }
    }
  } catch (err) {
    error(err instanceof Error ? err.message : String(err));
  }
}

function InlineInput({ initial, folder, except, depth, icon }: { initial: string; folder: string; except?: string; depth: number; icon: string }) {
  const [value, setValue] = useState(initial);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const input = ref.current!;
    input.focus();
    // The name without its extension is selected, as VS Code does when renaming.
    const dot = initial.lastIndexOf('.');
    input.setSelectionRange(0, dot > 0 ? dot : initial.length);
  }, [initial]);
  const problem = value !== initial ? nameProblem(value, folder, except) : undefined;
  return (
    <div className="tree-row editing" style={{ paddingLeft: 8 + depth * 8 }}>
      <span className="tree-twistie" />
      <Codicon name={icon} />
      <div className="tree-input-wrap">
        <input ref={ref} className={`input tree-input${problem ? ' invalid' : ''}`} value={value} spellCheck={false}
          onChange={e => setValue(e.target.value)}
          onBlur={() => { if (!problem) { void commitEdit(value); } else { editing.set(null); } }}
          onKeyDown={e => {
            e.stopPropagation();
            if (e.key === 'Enter' && !problem) { void commitEdit(value); }
            if (e.key === 'Escape') { editing.set(null); }
          }} />
        {problem && <div className="tree-input-problem">{problem}</div>}
      </div>
    </div>
  );
}

function rowMenu(entry: FileEntry) {
  const isFolder = entry.type === 'directory';
  const asEditor = isFolder ? folderEditorFor(entry.path) : undefined;
  return [
    ...(asEditor ? [
      { label: 'Open', run: () => editors.openEditor(asEditor.input(entry.path), { preview: false }) },
      null,
    ] : []),
    ...(isFolder ? [
      { label: 'New File...', run: () => startNewEntry('file', entry.path) },
      { label: 'New Folder...', run: () => startNewEntry('folder', entry.path) },
      null,
      { label: 'Open in Integrated Terminal', run: () => void executeCommand('workbench.action.terminal.newInFolder', entry.path) },
    ] : [
      { label: 'Open to the Side', run: () => openFile(entry.path, { pinned: true, side: true }) },
    ]),
    null,
    { label: 'Copy Path', run: () => void navigator.clipboard?.writeText(entry.path) },
    { label: 'Copy Relative Path', run: () => void navigator.clipboard?.writeText(relativePath(entry.path, workspaceFolder() ?? '')) },
    null,
    { label: 'Rename...', keybinding: 'F2', run: () => startRename(entry.path) },
    { label: 'Delete', keybinding: 'Delete', run: () => void deleteEntry(entry.path) },
  ];
}

export function ExplorerTree() {
  const folder = workspaceFolder();
  if (!folder) {
    return (
      <div className="view-welcome">
        <p>You have not yet opened a folder.</p>
        <button className="button wide" onClick={() => void executeCommand('workbench.action.files.openFolder')}>Open Folder</button>
      </div>
    );
  }
  const root = listingOf(folder);
  if (root && !Array.isArray(root)) { return <p className="view-empty">{root.error}</p>; }
  const rows = visibleRows(folder);
  const edit = editing();
  const selected = selectedPath();
  const activeResource = editors.activeInput()?.resource;

  const open = (entry: FileEntry, pinned: boolean) => {
    if (entry.type === 'directory') { setExpanded(entry.path, !isExpanded(entry.path)); } else { openFile(entry.path, { pinned }); }
  };

  const out: ReactNode[] = [];
  const newHere = (parent: string, depth: number) => edit && edit.kind !== 'rename' && key(edit.parent) === key(parent)
    ? <InlineInput key="new" initial="" folder={parent} depth={depth} icon={edit.kind === 'folder' ? 'folder' : 'file'} />
    : null;
  out.push(newHere(folder, 0));
  for (const { entry, depth } of rows) {
    const isFolder = entry.type === 'directory';
    if (edit?.kind === 'rename' && key(edit.path) === key(entry.path)) {
      out.push(<InlineInput key={entry.path} initial={entry.name} folder={dirname(entry.path)} except={entry.path} depth={depth} icon={isFolder ? 'folder' : iconFor(entry.path)} />);
    } else {
      const open_ = isFolder && isExpanded(entry.path);
      out.push(
        <div key={entry.path} role="treeitem" aria-expanded={isFolder ? open_ : undefined} aria-selected={selected === entry.path}
          className={`tree-row${selected === entry.path ? ' selected' : ''}${activeResource === entry.path ? ' active-file' : ''}`}
          style={{ paddingLeft: 8 + depth * 8 }} title={entry.path} draggable={false}
          onClick={() => { selectedPath.set(entry.path); open(entry, false); }}
          onDoubleClick={() => {
            // A folder an editor takes (a folder memory card) opens in it; the click before toggled it, so undo that.
            const asEditor = isFolder ? folderEditorFor(entry.path) : undefined;
            if (asEditor) { setExpanded(entry.path, !isExpanded(entry.path)); editors.openEditor(asEditor.input(entry.path), { preview: false }); }
            else if (!isFolder) { openFile(entry.path, { pinned: true }); }
          }}
          onContextMenu={e => { selectedPath.set(entry.path); showContextMenu(e, rowMenu(entry)); }}>
          <span className="tree-twistie">{isFolder && <Codicon name={open_ ? 'chevron-down' : 'chevron-right'} />}</span>
          {!isFolder && <Codicon name={iconFor(entry.path)} />}
          {isFolder && folderEditorFor(entry.path) && <Codicon name={folderEditorFor(entry.path)!.input(entry.path).icon ?? 'folder'} />}
          <span className="tree-label">{entry.name}</span>
        </div>,
      );
    }
    if (isFolder && isExpanded(entry.path)) { out.push(newHere(entry.path, depth + 1)); }
  }

  return (
    <div className="tree" role="tree" tabIndex={0}
      onContextMenu={e => {
        if (e.target === e.currentTarget) {
          showContextMenu(e, [
            { label: 'New File...', run: () => startNewEntry('file', folder) },
            { label: 'New Folder...', run: () => startNewEntry('folder', folder) },
          ]);
        }
      }}
      onKeyDown={e => {
        const at = rows.findIndex(r => r.entry.path === selected);
        const row = rows[at];
        const move = (i: number) => { const r = rows[Math.max(0, Math.min(rows.length - 1, i))]; if (r) { selectedPath.set(r.entry.path); } };
        if (e.key === 'ArrowDown') { e.preventDefault(); move(at + 1); }
        else if (e.key === 'ArrowUp') { e.preventDefault(); move(at < 0 ? 0 : at - 1); }
        else if (e.key === 'ArrowRight' && row?.entry.type === 'directory') { e.preventDefault(); if (isExpanded(row.entry.path)) { move(at + 1); } else { setExpanded(row.entry.path, true); } }
        else if (e.key === 'ArrowLeft' && row) {
          e.preventDefault();
          if (row.entry.type === 'directory' && isExpanded(row.entry.path)) { setExpanded(row.entry.path, false); }
          else { const parent = dirname(row.entry.path); if (key(parent) !== key(folder)) { selectedPath.set(parent); } }
        }
        else if (e.key === 'Enter' && row) { e.preventDefault(); open(row.entry, true); }
        else if (e.key === ' ' && row) { e.preventDefault(); open(row.entry, false); }
        else if (e.key === 'F2' && row) { e.preventDefault(); startRename(row.entry.path); }
        else if (e.key === 'Delete' && row) { e.preventDefault(); void deleteEntry(row.entry.path); }
      }}>
      {out}
    </div>
  );
}
