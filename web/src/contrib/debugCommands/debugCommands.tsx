// The Debug page, as Code Designer's: the script commands in `<Mods folder>/debug-commands.json` (bots, lobby tools,
// memory pokes, mod installers...) as cards by group, each run in a new terminal in the Mods folder (or its own
// working folder) with one click. Commands are added, edited and deleted here or in the file by hand; the page
// follows the file. A card's help opens its Markdown file's preview.
//
// Scripts reach the game through the Code Designer Bridge (127.0.0.1:8765), which Studio serves for the emulator
// it is connected to (server/src/console/bridge.ts).

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal, useSignals } from '../../base/signals';
import { executeCommand, registerCommand } from '../../platform/commands';
import { getSetting, registerConfiguration, updateSetting } from '../../platform/configuration';
import { registerEditorType } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { fs, joinPath, resolvePath, watchFolder } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { FILE_EDITOR } from '../files/textFiles';
import { newTerminal } from '../terminal/terminalView';
import {
  COMMANDS_FILE, commandLine, groupCommands, matches, parseCommands, serializeCommands, uniqueId,
  type DebugCommand, type DebugCommandsFile,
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
      <div className="dc-preview mono">{commandLine(c) || '(nothing to run)'}</div>
      <div className="dc-editor-actions">
        <button className="button" onClick={() => void submit()}>Save</button>
        <button className="button secondary" onClick={onClose}>Cancel</button>
      </div>
    </div>
  );
}

function DebugCommandsPage() {
  useSignals();
  const { folder, file, problem } = state();
  const mods = modsFolder();
  const [search, setSearch] = useState('');
  const [editing, setEditing] = useState<DebugCommand | null>(null);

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

  const groups = useMemo(() => groupCommands(file.commands.filter(c => matches(c, search))), [file, search]);
  const groupNames = useMemo(() => groupCommands(file.commands).map(g => g.name), [file]);

  const remove = async (c: DebugCommand) => {
    if (!await confirm(`Delete the command ${c.name}?`, `It is removed from ${COMMANDS_FILE}. The script itself is not touched.`, 'Delete')) { return; }
    try { await save({ ...file, commands: file.commands.filter(x => x.id !== c.id) }); } catch (err) { showError((err as Error).message); }
  };

  if (!mods) {
    return (
      <div className="dc-page">
        <h1>Debug</h1>
        <p>Script commands (bots, lobby tools, memory pokes) from a Mods folder's <code>{COMMANDS_FILE}</code>, as Code Designer's Debug page showed them.</p>
        <button className="button" onClick={() => void chooseFolder()}><Codicon name="folder-opened" /> Choose the Mods folder…</button>
      </div>
    );
  }

  return (
    <div className="dc-page">
      <div className="dc-header">
        <h1>Debug</h1>
        <span className="dc-folder" title={mods}>{mods}</span>
        <div className="dc-toolbar">
          <input className="input" placeholder="Search commands" value={search} onChange={e => setSearch(e.target.value)} />
          <button className="button" onClick={() => setEditing({ ...EMPTY, group: groupNames[0] ?? 'General' })}><Codicon name="add" /> Add Command</button>
          <button className="action" title="Open debug-commands.json" onClick={() => void editors.openEditor({ typeId: FILE_EDITOR, resource: joinPath(mods, COMMANDS_FILE), title: COMMANDS_FILE })}><Codicon name="json" /></button>
          <button className="action" title="Choose another Mods folder" onClick={() => void chooseFolder()}><Codicon name="folder-opened" /></button>
          <button className="action" title="Reload" onClick={() => void load(mods)}><Codicon name="refresh" /></button>
        </div>
      </div>
      {problem && <div className="dc-problem">{problem}</div>}
      {editing && <Editor key={editing.id || 'new'} start={editing} groups={groupNames} onClose={() => setEditing(null)} />}
      <div className="dc-groups">
        {folder === mods && !file.commands.length && !problem && <p className="dc-empty">No commands yet: add one, or put a {COMMANDS_FILE} in this folder.</p>}
        {groups.map(g => (
          <section key={g.name} className="dc-group">
            <h2>{g.name}</h2>
            <div className="dc-cards">
              {g.commands.map(c => (
                <div key={c.id} className="dc-card">
                  <div className="dc-card-head">
                    <span className="dc-card-name">{c.name}</span>
                    <span className="dc-card-actions">
                      {c.readme && <button className="action" title={`Help: ${c.readme}`} onClick={() => openHelp(c)}><Codicon name="question" /></button>}
                      <button className="action" title="Copy the command line" onClick={() => { void navigator.clipboard.writeText(commandLine(c)); info('Copied.'); }}><Codicon name="copy" /></button>
                      <button className="action" title="Edit" onClick={() => setEditing(c)}><Codicon name="edit" /></button>
                      <button className="action" title="Delete" onClick={() => void remove(c)}><Codicon name="trash" /></button>
                    </span>
                  </div>
                  {c.description && <div className="dc-card-desc">{c.description}</div>}
                  <div className="dc-card-run">
                    <code className="mono" title={commandLine(c)}>{commandLine(c)}</code>
                    <button className="button" title={`Run in a new terminal${c.cwd ? ` in ${c.cwd}` : ''}`} onClick={() => run(c)}><Codicon name="play" /> Run</button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        ))}
      </div>
    </div>
  );
}

export function activateDebugCommands(): void {
  registerConfiguration({
    id: 'debugCommands', title: 'Debug Commands', order: 60, properties: {
      [MODS_SETTING]: {
        type: 'string', default: '',
        description: `The Mods folder whose ${COMMANDS_FILE} the Debug page shows (Code Designer's: <repository>\\Mods).`,
      },
    },
  });
  registerEditorType({ typeId: DEBUG_COMMANDS, render: () => <DebugCommandsPage /> });
  registerCommand({ id: 'debugCommands.show', title: 'Debug Commands (Bots and Scripts)', category: 'Run', icon: 'debug-console', run: showDebugCommands });
}
