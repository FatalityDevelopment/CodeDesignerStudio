// The Debug page, as Code Designer's: the script commands in `<Mods folder>/debug-commands.json` (bots, lobby tools,
// memory pokes, mod installers...) as cards, each run in a new terminal in the Mods folder (or its own working
// folder) with one click. As the Settings editor: a search over every command and a table of contents of the
// categories (groups, " · " between levels), with each command line syntax-highlighted. Commands are added, edited,
// deleted, imported and exported here (or from the command palette) or in the file by hand; the page follows the
// file. A card's help opens its Markdown file's preview.
//
// Scripts reach the game through the Code Designer Bridge (127.0.0.1:8765), which Studio serves for the emulator
// it is connected to (server/src/console/bridge.ts).

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal, useSignals } from '../../base/signals';
import { executeCommand, registerCommand } from '../../platform/commands';
import { getSetting, registerConfiguration, updateSetting } from '../../platform/configuration';
import { registerEditorType } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { fs, joinPath, resolvePath, watchFolder } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import { showQuickPick } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { FILE_EDITOR } from '../files/textFiles';
import { newTerminal } from '../terminal/terminalView';
import {
  COMMANDS_FILE, GROUP_SEPARATOR, categoryTree, commandLine, groupCommands, highlightCommand, inCategory, matches,
  mergeCommands, parseCommands, serializeCommands, uniqueId, type Category, type DebugCommand, type DebugCommandsFile,
} from './debugCommandsModel';

export const DEBUG_COMMANDS = 'debugCommands.page';
const MODS_SETTING = 'debugCommands.modsFolder';

export function showDebugCommands(): void {
  editors.openEditor({ typeId: DEBUG_COMMANDS, resource: 'debug-commands', title: 'Debug', icon: 'debug-console' });
}

/** The Mods folder the commands live in ('' until one is chosen). */
function modsFolder(): string {
  return (getSetting<string>(MODS_SETTING) ?? '').trim();
}

/** The list as last read, and why it could not be read, if it could not. */
const state = signal<{ folder: string; file: DebugCommandsFile; problem: string }>({ folder: '', file: { version: 1, commands: [] }, problem: '' });

const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

async function load(folder: string): Promise<void> {
  if (!folder) { state.set({ folder, file: { version: 1, commands: [] }, problem: '' }); return; }
  try {
    const file = parseCommands(decode((await fs.read(joinPath(folder, COMMANDS_FILE))).bytes));
    state.set({ folder, file, problem: '' });
  } catch (err) {
    const missing = /not found|no such|ENOENT|404/i.test((err as Error).message);
    state.set({ folder, file: { version: 1, commands: [] }, problem: missing ? '' : `${COMMANDS_FILE} could not be read: ${(err as Error).message}` });
  }
}

let lastWrite = 0;

async function save(file: DebugCommandsFile): Promise<void> {
  const folder = modsFolder();
  if (!folder) { throw new Error('Choose the Mods folder first.'); }
  lastWrite = Date.now();
  await fs.write(joinPath(folder, COMMANDS_FILE), new TextEncoder().encode(serializeCommands(file)), { create: true });
  state.set({ folder, file, problem: '' });
}

async function chooseFolder(): Promise<void> {
  const path = await showFileDialog({ title: 'Choose the Mods folder (it holds debug-commands.json)', folders: true, key: 'debugCommands' });
  if (path) { await updateSetting(MODS_SETTING, path); }
}

function run(c: DebugCommand): void {
  const folder = modsFolder();
  void newTerminal(undefined, resolvePath(folder, c.cwd ?? ''), commandLine(c));
}

function openHelp(c: DebugCommand): void {
  const file = resolvePath(modsFolder(), (c.readme ?? '').split('#')[0]);
  void executeCommand('markdown.showPreview', { typeId: FILE_EDITOR, resource: file, title: '' });
}

/** The category the page shows ('' for all), and the command being edited (a new one has no id). */
const category = signal('');
const editing = signal<DebugCommand | null>(null);

/** A command line, coloured as code. */
function CommandLine({ line, className = '' }: { line: string; className?: string }) {
  if (!line) { return <code className={`dc-code mono ${className}`}><span className="dc-tok-empty">(nothing to run)</span></code>; }
  return (
    <code className={`dc-code mono ${className}`}>
      {highlightCommand(line).map((t, i) => <span key={i} className={`dc-tok-${t.kind}`}>{t.text}</span>)}
    </code>
  );
}

async function requireFolder(): Promise<string | undefined> {
  if (!modsFolder()) { await chooseFolder(); }
  const folder = modsFolder();
  if (folder && state().folder !== folder) { await load(folder); }
  return folder || undefined;
}

/** Opens the editor for a new command, in the shown category when that is a group. */
async function newCommand(): Promise<void> {
  showDebugCommands();
  if (!await requireFolder()) { return; }
  const groups = groupCommands(state().file.commands).map(g => g.name);
  const group = groups.includes(category()) ? category() : groups[0] ?? 'General';
  editing.set({ ...EMPTY, group });
}

/** Adds the commands of another debug-commands.json (Code Designer's, a shared one) to this list. */
async function importCommands(): Promise<void> {
  if (!await requireFolder()) { return; }
  const path = await showFileDialog({ title: 'Import commands from a debug-commands.json', filters: [{ label: 'JSON', extensions: ['json'] }], key: 'debugCommands:import' });
  if (!path) { return; }
  try {
    const incoming = parseCommands(decode((await fs.read(path)).bytes)).commands;
    const file = state().file;
    const { commands, added, skipped } = mergeCommands(file.commands, incoming);
    if (added) { await save({ ...file, commands }); }
    info(`Imported ${added} command${added === 1 ? '' : 's'}${skipped ? ` (${skipped} already here)` : ''}.`);
  } catch (err) {
    showError(`Could not import ${path}: ${(err as Error).message}`);
  }
}

/** Writes the shown category's commands (every command under All Commands) to a file of its own. */
async function exportCommands(): Promise<void> {
  if (!await requireFolder()) { return; }
  const { file } = state();
  const commands = file.commands.filter(c => inCategory(c, category()));
  if (!commands.length) { info('There are no commands to export.'); return; }
  const name = category() ? `${category().split(GROUP_SEPARATOR).join('-').toLowerCase().replace(/[^a-z0-9-]+/g, '-')}-commands.json` : COMMANDS_FILE;
  const path = await showFileDialog({ title: `Export ${commands.length} command${commands.length === 1 ? '' : 's'}`, save: true, defaultPath: joinPath(modsFolder(), name), filters: [{ label: 'JSON', extensions: ['json'] }], key: 'debugCommands:export' });
  if (!path) { return; }
  try {
    await fs.write(path, new TextEncoder().encode(serializeCommands({ version: file.version, commands })), { create: true });
    info(`Exported ${commands.length} command${commands.length === 1 ? '' : 's'} to ${path}.`);
  } catch (err) {
    showError(`Could not export: ${(err as Error).message}`);
  }
}

/** Searches every command from the command palette and runs the one picked. */
async function pickAndRun(): Promise<void> {
  if (!await requireFolder()) { return; }
  const commands = state().file.commands;
  if (!commands.length) { info(`No commands in ${COMMANDS_FILE} yet.`); return; }
  const picked = await showQuickPick(commands.map(c => ({
    label: c.name, description: c.group, detail: [c.description, commandLine(c)].filter(Boolean).join(' — '), icon: 'play', data: c,
  })), 'Run which debug command?');
  if (picked) { run(picked.data as DebugCommand); }
}

const EMPTY: DebugCommand = { id: '', group: '', name: '', description: '', interpreter: 'python', script: '', args: '', cwd: '', readme: '' };

function Editor({ start, groups, onClose }: { start: DebugCommand; groups: string[]; onClose: () => void }) {
  const [c, setC] = useState<DebugCommand>(start);
  const field = (key: keyof DebugCommand, label: string, props: { placeholder?: string; wide?: boolean; mono?: boolean; list?: string } = {}) => (
    <label className={`dc-field${props.wide ? ' wide' : ''}`}>
      <span>{label}</span>
      <input className={`input${props.mono ? ' mono' : ''}`} value={c[key] ?? ''} placeholder={props.placeholder} list={props.list}
        onChange={e => setC({ ...c, [key]: e.target.value })} />
    </label>
  );
  const submit = async () => {
    if (!c.name.trim()) { showError('Give the command a name.'); return; }
    const file = state().file;
    const taken = new Set(file.commands.filter(x => x.id !== start.id).map(x => x.id));
    const entry = { ...c, name: c.name.trim(), group: c.group.trim() || 'General', id: start.id || uniqueId(c.name, taken) };
    const commands = start.id ? file.commands.map(x => (x.id === start.id ? entry : x)) : [...file.commands, entry];
    try { await save({ ...file, commands }); onClose(); } catch (err) { showError((err as Error).message); }
  };
  return (
    <div className="dc-editor">
      <h2>{start.id ? `Edit ${start.name}` : 'New command'}</h2>
      <div className="dc-fields">
        {field('name', 'Name', { placeholder: 'Add bots' })}
        {field('group', 'Group', { placeholder: 'SOCOM II · Bots', list: 'dc-groups' })}
        {field('description', 'Description', { wide: true })}
        {field('interpreter', 'Interpreter', { placeholder: 'python (empty for a plain command)' })}
        {field('script', 'Script', { placeholder: 'SOCOM2/bots/socom_bots.py' })}
        {field('args', c.script ? 'Arguments' : 'Command', { wide: true, mono: true, placeholder: 'add 1 5' })}
        {field('cwd', 'Working folder', { placeholder: 'relative to the Mods folder ("" = Mods, ".." = its parent)' })}
        {field('readme', 'Help', { placeholder: 'SOCOM2/README.md#heading' })}
      </div>
      <datalist id="dc-groups">{groups.map(g => <option key={g} value={g} />)}</datalist>
      <CommandLine line={commandLine(c)} className="dc-preview" />
      <div className="dc-editor-actions">
        <button className="button" onClick={() => void submit()}>Save</button>
        <button className="button secondary" onClick={onClose}>Cancel</button>
      </div>
    </div>
  );
}

function Toc({ categories, depth, shown, onPick }: { categories: Category[]; depth: number; shown: string; onPick: (path: string) => void }) {
  return (
    <>
      {categories.map(cat => (
        <div key={cat.path}>
          <button className={`settings-toc-item dc-toc-item${shown === cat.path ? ' active' : ''}`} style={{ paddingLeft: 8 + depth * 14 }}
            title={cat.path} onClick={() => onPick(cat.path)}>
            <span className="dc-toc-name">{cat.name}</span><span className="dc-toc-count">{cat.count}</span>
          </button>
          {cat.children.length > 0 && <Toc categories={cat.children} depth={depth + 1} shown={shown} onPick={onPick} />}
        </div>
      ))}
    </>
  );
}

function Card({ c, onDelete }: { c: DebugCommand; onDelete: (c: DebugCommand) => void }) {
  const line = commandLine(c);
  return (
    <div className="dc-card">
      <div className="dc-card-head">
        <span className="dc-card-name">{c.name}</span>
        <span className="dc-card-actions">
          {c.readme && <button className="action" title={`Help: ${c.readme}`} onClick={() => openHelp(c)}><Codicon name="question" /></button>}
          <button className="action" title="Copy the command line" onClick={() => { void navigator.clipboard.writeText(line); info('Copied.'); }}><Codicon name="copy" /></button>
          <button className="action" title="Edit" onClick={() => editing.set(c)}><Codicon name="edit" /></button>
          <button className="action" title="Delete" onClick={() => onDelete(c)}><Codicon name="trash" /></button>
        </span>
      </div>
      {c.description && <div className="dc-card-desc">{c.description}</div>}
      <CommandLine line={line} />
      <div className="dc-card-run">
        {c.cwd && <span className="dc-card-cwd" title="Working folder, relative to the Mods folder"><Codicon name="folder" /> {c.cwd}</span>}
        <button className="button" title={`Run in a new terminal${c.cwd ? ` in ${c.cwd}` : ''}`} onClick={() => run(c)}><Codicon name="play" /> Run</button>
      </div>
    </div>
  );
}

function DebugCommandsPage() {
  useSignals();
  const { folder, file, problem } = state();
  const mods = modsFolder();
  const [search, setSearch] = useState('');
  const shownCategory = category();
  const edited = editing();
  const list = useRef<HTMLDivElement>(null);

  // Load the list for the chosen folder, and again when its file changes (by hand, by git, by Code Designer).
  useEffect(() => {
    void load(mods);
    if (!mods) { return undefined; }
    const watch = watchFolder(mods, changes => {
      if (Date.now() - lastWrite < 1500) { return; }
      if (changes.some(ch => ch.path.toLowerCase().endsWith(COMMANDS_FILE))) { void load(mods); }
    });
    return () => watch.dispose();
  }, [mods]);

  const tree = useMemo(() => categoryTree(file.commands), [file]);
  const groupNames = useMemo(() => groupCommands(file.commands).map(g => g.name), [file]);
  // A search covers every category, as the Settings editor's does.
  const shown = useMemo(
    () => file.commands.filter(c => (search.trim() ? matches(c, search) : inCategory(c, shownCategory))),
    [file, search, shownCategory],
  );
  const groups = useMemo(() => groupCommands(shown), [shown]);
  useEffect(() => { list.current?.scrollTo({ top: 0 }); }, [shownCategory, search]);
  // A category that is gone (its last command deleted, the file changed) falls back to all.
  useEffect(() => {
    if (shownCategory && !file.commands.some(c => inCategory(c, shownCategory))) { category.set(''); }
  }, [file, shownCategory]);

  const remove = async (c: DebugCommand) => {
    if (!await confirm(`Delete the command ${c.name}?`, `It is removed from ${COMMANDS_FILE}. The script itself is not touched.`, 'Delete')) { return; }
    try { await save({ ...file, commands: file.commands.filter(x => x.id !== c.id) }); } catch (err) { showError((err as Error).message); }
  };

  if (!mods) {
    return (
      <div className="dc-page dc-setup">
        <h1>Debug</h1>
        <p>Script commands (bots, lobby tools, memory pokes) from a Mods folder's <code>{COMMANDS_FILE}</code>, as Code Designer's Debug page showed them.</p>
        <p>Choose the folder here, or in Settings under Debug Commands › Mods Folder.</p>
        <div className="dc-setup-actions">
          <button className="button" onClick={() => void chooseFolder()}><Codicon name="folder-opened" /> Choose the Mods folder…</button>
          <button className="button secondary" onClick={() => void executeCommand('workbench.action.openSettings')}><Codicon name="settings-gear" /> Open Settings</button>
        </div>
      </div>
    );
  }

  const searching = !!search.trim();
  const title = searching
    ? `${shown.length} Command${shown.length === 1 ? '' : 's'} Found`
    : shownCategory ? shownCategory.split(GROUP_SEPARATOR).join(' › ') : 'All Commands';
  const sectionTitle = (group: string) => (!searching && shownCategory === group ? '' : group.split(GROUP_SEPARATOR).join(' › '));

  return (
    <div className="dc-page">
      <div className="dc-header">
        <div className="settings-search dc-search">
          <Codicon name="search" />
          <input className="input" placeholder="Search commands: name, group, description, command line" value={search} spellCheck={false}
            aria-label="Search commands" autoFocus onChange={e => setSearch(e.target.value)}
            onKeyDown={e => { if (e.key === 'Escape') { setSearch(''); } }} />
          {searching && <button className="action" title="Clear" onClick={() => setSearch('')}><Codicon name="close" /></button>}
        </div>
        <div className="dc-toolbar">
          <button className="button" onClick={() => void newCommand()}><Codicon name="add" /> New Command</button>
          <button className="action" title="Import commands from another debug-commands.json" onClick={() => void importCommands()}><Codicon name="cloud-download" /></button>
          <button className="action" title={`Export ${shownCategory ? `the ${shownCategory} commands` : 'every command'} to a file`} onClick={() => void exportCommands()}><Codicon name="cloud-upload" /></button>
          <button className="action" title="Open debug-commands.json" onClick={() => void editors.openEditor({ typeId: FILE_EDITOR, resource: joinPath(mods, COMMANDS_FILE), title: COMMANDS_FILE })}><Codicon name="json" /></button>
          <button className="action" title={`Mods folder: ${mods}\nChoose another`} onClick={() => void chooseFolder()}><Codicon name="folder-opened" /></button>
          <button className="action" title="Reload" onClick={() => void load(mods)}><Codicon name="refresh" /></button>
        </div>
      </div>
      {problem && <div className="dc-problem">{problem}</div>}
      <div className="dc-body">
        <nav className="settings-toc dc-toc" aria-label="Command categories">
          <button className={`settings-toc-item dc-toc-item${!searching && !shownCategory ? ' active' : ''}`} onClick={() => { setSearch(''); category.set(''); }}>
            <span className="dc-toc-name">All Commands</span><span className="dc-toc-count">{file.commands.length}</span>
          </button>
          <Toc categories={tree} depth={0} shown={searching ? '\0' : shownCategory} onPick={path => { setSearch(''); category.set(path); }} />
          <div className="dc-toc-folder" title={mods}><Codicon name="folder" /> {mods}</div>
        </nav>
        <div className="dc-list" ref={list}>
          <h2 className="settings-group-title">{title}</h2>
          {edited && <Editor key={edited.id || 'new'} start={edited} groups={groupNames} onClose={() => editing.set(null)} />}
          {folder === mods && !file.commands.length && !problem && <p className="dc-empty">No commands yet: add one, import some, or put a {COMMANDS_FILE} in this folder.</p>}
          {searching && !shown.length && <p className="view-empty">No Commands Found</p>}
          {groups.map(g => (
            <section key={g.name} className="dc-group">
              {sectionTitle(g.name) && <h3>{sectionTitle(g.name)}</h3>}
              <div className="dc-cards">{g.commands.map(c => <Card key={c.id} c={c} onDelete={c2 => void remove(c2)} />)}</div>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}

export function activateDebugCommands(): void {
  registerConfiguration({
    id: 'debugCommands', title: 'Debug Commands', order: 60, properties: {
      [MODS_SETTING]: {
        type: 'string', default: '', path: 'folder', common: true,
        description: `The Mods folder whose ${COMMANDS_FILE} the Debug page shows (Code Designer's: <repository>\\Mods).`,
      },
    },
  });
  registerEditorType({ typeId: DEBUG_COMMANDS, render: () => <DebugCommandsPage /> });
  registerCommand({ id: 'debugCommands.show', title: 'Debug Commands (Bots and Scripts)', category: 'Run', icon: 'debug-console', run: showDebugCommands });
  registerCommand({ id: 'debugCommands.run', title: 'Run Debug Command...', category: 'Debug Commands', icon: 'play', run: pickAndRun });
  registerCommand({ id: 'debugCommands.new', title: 'New Command', category: 'Debug Commands', icon: 'add', run: newCommand });
  registerCommand({ id: 'debugCommands.import', title: 'Import Commands...', category: 'Debug Commands', icon: 'cloud-download', run: importCommands });
  registerCommand({ id: 'debugCommands.export', title: 'Export Commands...', category: 'Debug Commands', icon: 'cloud-upload', run: exportCommands });
  registerCommand({ id: 'debugCommands.chooseFolder', title: 'Choose the Mods Folder...', category: 'Debug Commands', icon: 'folder-opened', run: chooseFolder });
}
