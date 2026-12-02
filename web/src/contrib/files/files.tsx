// Files: the file editor type, the File, Edit and Selection menus, saving, the status-bar items of the active code
// editor (Ln/Col, indentation, encoding, line endings, language) and quick open over the workspace's files.

import { effect } from '../../base/signals';
import { ENCODING_LABELS, type Encoding } from '../../base/encoding';
import { registerCommand } from '../../platform/commands';
import { getSetting, updateSetting } from '../../platform/configuration';
import { fileEditorFor, registerEditorType, registerMenuItem, registerStatusItem, type MenuId } from '../../platform/contributions';
import { showFileDialog } from '../../platform/fileDialog';
import { basename } from '../../platform/fileSystem';
import { registerKeybinding } from '../../platform/keybindings';
import { fuzzyScore, registerQuickOpenProvider, showInputBox, showQuickPick } from '../../platform/quickInput';
import { activeGroup, activeTab, type EditorInput } from '../../workbench/editors';
import * as editors from '../../workbench/editorService';
import { codeEditorFor, cursorVersion } from './codeEditor';
import { FileEditor } from './fileEditor';
import {
  anyDirty, FILE_EDITOR, fileInput, fileState, iconFor, loadFile, loadMonaco, newUntitledResource,
  revertFile, saveAll, saveFile, saveFileAs, startTextFiles,
} from './textFiles';
import { closeFolder, openFolder, workspaceFiles, workspaceFolder } from './workspace';

/**
 * Opens a file in an editor (a preview unless `pinned`, when previews are on): the editor a feature registered
 * for its kind (`registerFileEditor`), else the text editor.
 */
export function openFile(path: string, options: { pinned?: boolean; side?: boolean } = {}): void {
  const preview = !options.pinned && getSetting<boolean>('workbench.editor.enablePreview');
  const custom = fileEditorFor(path);
  editors.openEditor(custom ? custom.input(path) : fileInput(path), { preview, group: options.side ? 'side' : undefined });
}

/** Opens a file as text, even when another editor is registered for its kind. */
export function openFileAsText(path: string): void {
  editors.openEditor(fileInput(path), { preview: false });
}

/** The active editor's Monaco editor and file, when the active editor is a text file. */
export function activeCode() {
  cursorVersion();
  const s = editors.editors();
  const tab = activeTab(s);
  if (!tab || tab.input.typeId !== FILE_EDITOR) { return undefined; }
  const editor = codeEditorFor(activeGroup(s).id, tab.input.resource);
  const state = fileState(tab.input.resource);
  return editor && state?.status === 'text' ? { editor, file: state.file, input: tab.input } : undefined;
}

function activeResource(arg?: unknown): string | undefined {
  const input = arg as EditorInput | undefined;
  if (input?.typeId === FILE_EDITOR) { return input.resource; }
  const active = editors.activeInput();
  return active?.typeId === FILE_EDITOR ? active.resource : undefined;
}

/** Runs a Monaco action on the active code editor (the Edit and Selection menus). */
function trigger(action: string): void {
  const code = activeCode();
  if (!code) { return; }
  code.editor.focus();
  code.editor.trigger('menu', action, null);
}

const hasCode = () => !!activeCode();

interface EditAction { id: string; title: string; action: string; menu: MenuId; group: string; order: number; category?: string }

const EDIT_ACTIONS: EditAction[] = [
  { id: 'undo', title: 'Undo', action: 'undo', menu: 'edit', group: '1_do', order: 1 },
  { id: 'redo', title: 'Redo', action: 'redo', menu: 'edit', group: '1_do', order: 2 },
  { id: 'editor.action.clipboardCutAction', title: 'Cut', action: 'editor.action.clipboardCutAction', menu: 'edit', group: '2_ccp', order: 1 },
  { id: 'editor.action.clipboardCopyAction', title: 'Copy', action: 'editor.action.clipboardCopyAction', menu: 'edit', group: '2_ccp', order: 2 },
  { id: 'editor.action.clipboardPasteAction', title: 'Paste', action: 'editor.action.clipboardPasteAction', menu: 'edit', group: '2_ccp', order: 3 },
  { id: 'actions.find', title: 'Find', action: 'actions.find', menu: 'edit', group: '3_find', order: 1 },
  { id: 'editor.action.startFindReplaceAction', title: 'Replace', action: 'editor.action.startFindReplaceAction', menu: 'edit', group: '3_find', order: 2 },
  { id: 'editor.action.commentLine', title: 'Toggle Line Comment', action: 'editor.action.commentLine', menu: 'edit', group: '4_comment', order: 1 },
  { id: 'editor.action.blockComment', title: 'Toggle Block Comment', action: 'editor.action.blockComment', menu: 'edit', group: '4_comment', order: 2 },
  { id: 'editor.action.formatDocument', title: 'Format Document', action: 'editor.action.formatDocument', menu: 'edit', group: '5_format', order: 1 },
  { id: 'editor.action.selectAll', title: 'Select All', action: 'editor.action.selectAll', menu: 'selection', group: '1_basic', order: 1 },
  { id: 'editor.action.smartSelect.expand', title: 'Expand Selection', action: 'editor.action.smartSelect.expand', menu: 'selection', group: '1_basic', order: 2 },
  { id: 'editor.action.smartSelect.shrink', title: 'Shrink Selection', action: 'editor.action.smartSelect.shrink', menu: 'selection', group: '1_basic', order: 3 },
  { id: 'editor.action.copyLinesUpAction', title: 'Copy Line Up', action: 'editor.action.copyLinesUpAction', menu: 'selection', group: '2_line', order: 1 },
  { id: 'editor.action.copyLinesDownAction', title: 'Copy Line Down', action: 'editor.action.copyLinesDownAction', menu: 'selection', group: '2_line', order: 2 },
  { id: 'editor.action.moveLinesUpAction', title: 'Move Line Up', action: 'editor.action.moveLinesUpAction', menu: 'selection', group: '2_line', order: 3 },
  { id: 'editor.action.moveLinesDownAction', title: 'Move Line Down', action: 'editor.action.moveLinesDownAction', menu: 'selection', group: '2_line', order: 4 },
  { id: 'editor.action.insertCursorAbove', title: 'Add Cursor Above', action: 'editor.action.insertCursorAbove', menu: 'selection', group: '3_multi', order: 1 },
  { id: 'editor.action.insertCursorBelow', title: 'Add Cursor Below', action: 'editor.action.insertCursorBelow', menu: 'selection', group: '3_multi', order: 2 },
  { id: 'editor.action.addSelectionToNextFindMatch', title: 'Add Next Occurrence', action: 'editor.action.addSelectionToNextFindMatch', menu: 'selection', group: '3_multi', order: 3 },
  { id: 'editor.action.selectHighlights', title: 'Select All Occurrences', action: 'editor.action.selectHighlights', menu: 'selection', group: '3_multi', order: 4 },
];

async function changeLanguage(): Promise<void> {
  const code = activeCode();
  if (!code) { return; }
  const monaco = await loadMonaco();
  const current = code.file.model.getLanguageId();
  const items = monaco.languages.getLanguages()
    .map(l => ({ label: l.aliases?.[0] ?? l.id, description: `(${l.id})`, data: l.id, icon: l.id === current ? 'check' : undefined }))
    .sort((a, b) => a.label.localeCompare(b.label));
  const picked = await showQuickPick(items, 'Select Language Mode');
  if (picked) { monaco.editor.setModelLanguage(code.file.model, picked.data as string); }
}

async function changeEol(): Promise<void> {
  const code = activeCode();
  if (!code) { return; }
  const monaco = await loadMonaco();
  const picked = await showQuickPick([{ label: 'LF', data: monaco.editor.EndOfLineSequence.LF }, { label: 'CRLF', data: monaco.editor.EndOfLineSequence.CRLF }], 'Select End of Line Sequence');
  if (picked) { code.file.model.pushEOL(picked.data as number); }
}

async function changeIndentation(): Promise<void> {
  const code = activeCode();
  if (!code) { return; }
  const model = code.file.model;
  const picked = await showQuickPick([
    { label: 'Indent Using Spaces', data: 'spaces' },
    { label: 'Indent Using Tabs', data: 'tabs' },
    { label: 'Detect Indentation from Content', data: 'detect' },
    { label: 'Convert Indentation to Spaces', data: 'toSpaces' },
    { label: 'Convert Indentation to Tabs', data: 'toTabs' },
  ], 'Select Action');
  if (!picked) { return; }
  switch (picked.data) {
    case 'detect': model.detectIndentation(getSetting('editor.insertSpaces'), getSetting('editor.tabSize')); return;
    case 'toSpaces': trigger('editor.action.indentationToSpaces'); return;
    case 'toTabs': trigger('editor.action.indentationToTabs'); return;
  }
  const size = await showQuickPick([1, 2, 3, 4, 5, 6, 7, 8].map(n => ({
    label: String(n), description: n === model.getOptions().tabSize ? 'Configured Tab Size' : undefined, data: n,
  })), 'Select Tab Size for the Current File');
  if (size) { model.updateOptions({ insertSpaces: picked.data === 'spaces', tabSize: size.data as number }); }
}

async function changeEncoding(): Promise<void> {
  const code = activeCode();
  if (!code) { return; }
  const picked = await showQuickPick((Object.keys(ENCODING_LABELS) as Encoding[]).map(e => ({
    label: ENCODING_LABELS[e], data: e, icon: e === code.file.encoding ? 'check' : undefined,
  })), 'Save with Encoding');
  if (picked && picked.data !== code.file.encoding) {
    code.file.encoding = picked.data as Encoding;
    await saveFile(code.file.resource);
  }
}

async function gotoLine(): Promise<void> {
  const code = activeCode();
  if (!code) { return; }
  const lines = code.file.model.getLineCount();
  const value = await showInputBox({
    title: 'Go to Line', placeholder: `Type a line number between 1 and ${lines}, optionally :column`,
    validate: v => (/^\s*\d+(\s*:\s*\d+)?\s*$/.test(v) || !v ? undefined : 'Type a line number'),
  });
  const match = value && /^\s*(\d+)(?:\s*:\s*(\d+))?/.exec(value);
  if (!match) { return; }
  const lineNumber = Math.min(lines, Math.max(1, Number(match[1])));
  const column = Number(match[2] ?? 1);
  code.editor.setPosition({ lineNumber, column });
  code.editor.revealLineInCenter(lineNumber);
  code.editor.focus();
}

export function activateFiles(): void {
  registerEditorType({
    typeId: FILE_EDITOR,
    render: (input, groupId) => <FileEditor input={input} groupId={groupId} />,
    save: input => saveFile(input.resource),
    revert: input => revertFile(input.resource),
  });
  startTextFiles();

  const commands: Array<{ id: string; title: string; category?: string; run: (arg?: unknown) => unknown; keys?: string[]; menu?: [MenuId, string, number, string?]; enabled?: () => boolean }> = [
    { id: 'workbench.action.files.newUntitledFile', title: 'New Text File', category: 'File', keys: ['ctrl+n', 'ctrl+alt+n'], menu: ['file', '1_new', 1],
      // With text (another feature's "Open in Editor"), the new file starts with it.
      run: async arg => {
        const resource = newUntitledResource();
        const state = await loadFile(resource);
        if (typeof arg === 'string' && state.status === 'text') { state.file.model.setValue(arg); }
        editors.openEditor({ typeId: FILE_EDITOR, resource, title: resource.slice(9), icon: 'file' });
      } },
    { id: 'workbench.action.files.openFile', title: 'Open File...', category: 'File', keys: ['ctrl+o'], menu: ['file', '2_open', 1],
      run: async () => { const path = await showFileDialog({ title: 'Open File', defaultPath: workspaceFolder() ?? undefined }); if (path) { openFile(path, { pinned: true }); } } },
    { id: 'workbench.action.files.openFolder', title: 'Open Folder...', category: 'File', menu: ['file', '2_open', 2],
      run: async () => { const path = await showFileDialog({ title: 'Open Folder', folders: true, defaultPath: workspaceFolder() ?? undefined }); if (path) { openFolder(path); } } },
    { id: 'workbench.action.closeFolder', title: 'Close Folder', category: 'Workspaces', menu: ['file', '6_close', 3], enabled: () => !!workspaceFolder(), run: closeFolder },
    { id: 'workbench.action.files.save', title: 'Save', category: 'File', keys: ['ctrl+s'], menu: ['file', '4_save', 1],
      enabled: () => !!activeResource(), run: arg => { const r = activeResource(arg); if (r) { return saveFile(r); } } },
    { id: 'workbench.action.files.saveAs', title: 'Save As...', category: 'File', keys: ['ctrl+shift+s'], menu: ['file', '4_save', 2],
      enabled: () => !!activeResource(), run: arg => { const r = activeResource(arg); if (r) { return saveFileAs(r); } } },
    { id: 'workbench.action.files.saveAll', title: 'Save All', category: 'File', keys: ['ctrl+alt+s'], menu: ['file', '4_save', 3], enabled: anyDirty, run: saveAll },
    { id: 'workbench.action.files.revert', title: 'Revert File', category: 'File', menu: ['file', '5_revert', 1],
      enabled: () => !!activeResource(), run: arg => { const r = activeResource(arg); if (r) { return revertFile(r); } } },
    { id: 'workbench.action.gotoLine', title: 'Go to Line/Column...', keys: ['ctrl+g'], menu: ['go', '3_location', 1], enabled: hasCode, run: gotoLine },
    { id: 'workbench.action.editor.changeLanguageMode', title: 'Change Language Mode', enabled: hasCode, run: changeLanguage },
    { id: 'workbench.action.editor.changeEOL', title: 'Change End of Line Sequence', enabled: hasCode, run: changeEol },
    { id: 'editor.action.indentationToSpaces', title: 'Change Indentation', enabled: hasCode, run: changeIndentation },
    { id: 'workbench.action.editor.changeEncoding', title: 'Change File Encoding', enabled: hasCode, run: changeEncoding },
    { id: 'editor.action.toggleWordWrap', title: 'Toggle Word Wrap', category: 'View', keys: ['alt+z'], menu: ['view', '4_editor_toggles', 1, 'Word Wrap'],
      run: () => updateSetting('editor.wordWrap', getSetting('editor.wordWrap') === 'off' ? 'on' : 'off') },
    { id: 'editor.action.toggleMinimap', title: 'Toggle Minimap', category: 'View', menu: ['view', '4_editor_toggles', 2, 'Minimap'],
      run: () => updateSetting('editor.minimap.enabled', !getSetting<boolean>('editor.minimap.enabled')) },
  ];
  for (const c of commands) {
    registerCommand({ id: c.id, title: c.title, category: c.category, run: c.run, enabled: c.enabled });
    for (const key of c.keys ?? []) { registerKeybinding({ key, command: c.id }); }
    if (c.menu) { registerMenuItem({ menu: c.menu[0], group: c.menu[1], order: c.menu[2], title: c.menu[3], command: c.id }); }
  }
  for (const a of EDIT_ACTIONS) {
    registerCommand({ id: a.id, title: a.title, category: a.category, enabled: hasCode, run: () => trigger(a.action) });
    registerMenuItem({ menu: a.menu, group: a.group, order: a.order, command: a.id });
  }

  // The active code editor's status-bar items, as VS Code's (right side).
  const item = (id: string, priority: number, text: () => string, command: string, tooltip: string) => registerStatusItem({
    id, alignment: 'right', priority, text, command, tooltip: () => tooltip, visible: hasCode,
  });
  item('editor.selection', 100, () => {
    const code = activeCode();
    const sel = code?.editor.getSelection();
    if (!code || !sel) { return ''; }
    const chars = code.file.model.getValueLengthInRange(sel);
    return `Ln ${sel.positionLineNumber}, Col ${sel.positionColumn}${chars ? ` (${chars} selected)` : ''}`;
  }, 'workbench.action.gotoLine', 'Go to Line/Column');
  item('editor.indentation', 99, () => {
    const o = activeCode()?.file.model.getOptions();
    return o ? `${o.insertSpaces ? 'Spaces' : 'Tab Size'}: ${o.tabSize}` : '';
  }, 'editor.action.indentationToSpaces', 'Select Indentation');
  item('editor.encoding', 98, () => { const c = activeCode(); return c ? ENCODING_LABELS[c.file.encoding] : ''; },
    'workbench.action.editor.changeEncoding', 'Select Encoding');
  item('editor.eol', 97, () => (activeCode()?.file.model.getEOL() === '\r\n' ? 'CRLF' : 'LF'),
    'workbench.action.editor.changeEOL', 'Select End of Line Sequence');
  item('editor.mode', 96, () => {
    const id = activeCode()?.file.model.getLanguageId();
    return id ? (LANGUAGE_NAMES.get(id) ?? id) : '';
  }, 'workbench.action.editor.changeLanguageMode', 'Select Language Mode');
  void loadMonaco().then(monaco => {
    for (const l of monaco.languages.getLanguages()) { LANGUAGE_NAMES.set(l.id, l.aliases?.[0] ?? l.id); }
    cursorVersion.update(v => v + 1);
  });

  // Quick open: the workspace's files, best matches first.
  registerQuickOpenProvider({
    id: 'files', label: 'files',
    items: async query => {
      const folder = workspaceFolder();
      if (!folder || !query.trim()) { return []; }
      const sep = folder.includes('\\') ? '\\' : '/';
      return (await workspaceFiles())
        .map(rel => ({ rel, score: fuzzyScore(rel, query) }))
        .filter((m): m is { rel: string; score: number } => m.score !== null)
        .sort((a, b) => b.score - a.score)
        .slice(0, 100)
        .map(({ rel }) => {
          const path = `${folder.replace(/[\\/]+$/, '')}${sep}${rel.split('/').join(sep)}`;
          const dir = rel.includes('/') ? rel.slice(0, rel.lastIndexOf('/')) : '';
          return { label: basename(rel), description: dir, icon: iconFor(rel), run: () => openFile(path, { pinned: true }) };
        });
    },
  });

  // The window title follows the active editor and folder, as VS Code's.
  effect(() => {
    const input = editors.activeInput();
    const folder = workspaceFolder();
    const dirty = editors.editors().groups.some(g => g.tabs.some(t => t.dirty && t.key === g.activeKey));
    document.title = [input && `${dirty ? '● ' : ''}${input.title}`, folder && basename(folder), 'Code Designer'].filter(Boolean).join(' - ');
  });

  // Leaving with unsaved changes: the browser asks.
  window.addEventListener('beforeunload', e => { if (anyDirty()) { e.preventDefault(); } });
}

const LANGUAGE_NAMES = new Map<string, string>();
