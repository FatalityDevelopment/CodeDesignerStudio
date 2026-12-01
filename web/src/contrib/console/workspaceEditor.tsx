// The console workspace editor: a .cdps2 (.cdn64, .cdsnes …) file as a form: how the emulator starts, the game,
// firmware, memory cards and other media, controller bindings and the editors to open. Changes are saved to
// the file as they are made; Edit as JSON opens the text. Opening one makes it the workspace F5 starts.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { showFileDialog } from '../../platform/fileDialog';
import { basename } from '../../platform/fileSystem';
import { error as showError } from '../../platform/notifications';
import type { EditorInput } from '../../workbench/editors';
import { onDidChangeFiles } from '../files/workspace';
import { openFileAsText } from '../files/files';
import { description, status } from './consoleService';
import {
  activeWorkspace, fromWorkspacePath, readWorkspace, setActiveWorkspace, toWorkspacePath, workspaceConsole,
  workspaceEmulator, writeWorkspace, type ConsoleWorkspace,
} from './consoleWorkspace';
import { consoleInfo } from '../../platform/consoles';

export const WORKSPACE_EDITOR = 'console.workspace';

export function workspaceInput(path: string): EditorInput {
  return { typeId: WORKSPACE_EDITOR, resource: path, title: basename(path), icon: 'game', description: path };
}

/** The editors a workspace can open after starting, and their commands. */
export const LAYOUT_EDITORS: Array<{ id: string; name: string; command: string }> = [
  { id: 'game', name: 'Game', command: 'console.openGame' },
  { id: 'disassembly', name: 'Disassembly', command: 'console.showDisassembly' },
  { id: 'memory', name: 'Memory', command: 'console.showMemory' },
  { id: 'setup', name: 'Console Setup', command: 'console.setup' },
];

function PathField({ label, value, file, onChange, title, filters, folders }: {
  label: string; value: string | undefined; file: string; title: string;
  filters?: Array<{ label: string; extensions: string[] }>; onChange: (next: string | undefined) => void;
  /** Also offer a folder (a slot taking PCSX2's folder memory cards). */
  folders?: boolean;
}) {
  return (
    <>
      <label>{label}</label>
      <div className="ws-path">
        <input className="input" value={value ?? ''} spellCheck={false} placeholder="(none)"
          onChange={e => onChange(e.target.value || undefined)} />
        <button className="button secondary" onClick={async () => {
          const picked = await showFileDialog({ title, filters, defaultPath: value ? fromWorkspacePath(file, value) : undefined, key: `ws:${label}` });
          if (picked) { onChange(toWorkspacePath(file, picked)); }
        }}>Browse…</button>
        {folders && <button className="button secondary" title="A folder of saves, as PCSX2's folder memory cards" onClick={async () => {
          const picked = await showFileDialog({ title: `${title} (a folder)`, folders: true, defaultPath: value ? fromWorkspacePath(file, value) : undefined, key: `ws:${label}:folder` });
          if (picked) { onChange(toWorkspacePath(file, picked)); }
        }}>Folder…</button>}
        {value && <button className="action" title="Clear" onClick={() => onChange(undefined)}><Codicon name="close" /></button>}
      </div>
    </>
  );
}

function WorkspaceForm({ path }: { path: string }) {
  const [workspace, setWorkspace] = useState<ConsoleWorkspace | null>(null);
  const [problems, setProblems] = useState<string[]>([]);
  const [argsText, setArgsText] = useState('');
  const active = activeWorkspace();
  const connected = status().state === 'connected';
  const d = description();

  const load = async () => {
    const { workspace: w, problems: p } = await readWorkspace(path);
    setProblems(p);
    setWorkspace(w ?? null);
    if (w) { setArgsText(w.emulator.args.join('\n')); setActiveWorkspace(path, w); }
  };
  useEffect(() => { void load(); }, [path]);
  // Edited as JSON (or elsewhere): read it again.
  useEffect(() => {
    const watching = onDidChangeFiles(changes => {
      if (changes.some(c => c.path.toLowerCase() === path.toLowerCase())) { void load(); }
    });
    return () => watching.dispose();
  }, [path]);

  if (problems.length) {
    return (
      <div className="accounts"><div className="accounts-inner">
        <h1>{basename(path)}</h1>
        {problems.map(p => <div key={p} className="chat-notice error"><Codicon name="error" /><span>{p}</span></div>)}
        <p><button className="button" onClick={() => openFileAsText(path)}>Edit as JSON</button></p>
      </div></div>
    );
  }
  if (!workspace) { return <div className="editor-loading" />; }

  const info_ = consoleInfo(workspace.console);
  const save = (next: ConsoleWorkspace) => {
    setWorkspace(next);
    void writeWorkspace(path, next).catch(err => showError(`Saving ${basename(path)}: ${(err as Error).message}`));
  };
  const runningThis = connected && d?.system.id === workspace.console;
  const gameFilters = info_?.games.length ? [{ label: `${info_.name} games`, extensions: info_.games }] : undefined;
  const firmwareNames = [...new Set([...(info_?.firmware.map(f => f.name) ?? []), ...Object.keys(workspace.firmware ?? {})])];
  const slots = [...new Set([...(runningThis ? d!.storage.map(s => s.id) : []), ...Object.keys(workspace.storage ?? {})])];
  const editorsOpen = new Set(workspace.layout?.editors ?? []);

  return (
    <div className="accounts">
      <div className="accounts-inner wide">
        <div className="mcp-title">
          <h1><input className="ws-name" value={workspace.name} spellCheck={false} aria-label="Workspace name"
            onChange={e => save({ ...workspace, name: e.target.value })} /></h1>
          <span className="muted">{info_?.name ?? workspace.console}{active?.path === path ? ' · active (F5 starts it)' : ''}</span>
          <span className="spacer" />
          {runningThis
            ? <button className="button secondary" onClick={() => void executeCommand('console.stop')}><Codicon name="debug-stop" /> Stop</button>
            : <button className="button" onClick={() => { setActiveWorkspace(path, workspace); void executeCommand('console.start'); }}><Codicon name="debug-start" /> Start</button>}
          <button className="button secondary" disabled={!runningThis} title="Save the cards in the slots and the open editors into this workspace"
            onClick={() => void executeCommand('console.saveWorkspaceSetup')}><Codicon name="save" /> Save Current Setup</button>
          <button className="button secondary" onClick={() => openFileAsText(path)}><Codicon name="json" /> Edit as JSON</button>
        </div>

        <section className="account-card">
          <header><Codicon name="debug-alt" /><h2>Emulator</h2></header>
          <div className="form-grid">
            {(info_?.emulators.length ?? 0) > 0 && (
              <>
                <label>Emulator</label>
                <select className="input" value={workspace.emulator.id ?? ''} onChange={e => {
                  const spec = info_!.emulators.find(x => x.id === e.target.value);
                  if (!spec) { return; }
                  const next = { ...workspaceEmulator(spec), cwd: workspace.emulator.cwd };
                  setArgsText(next.args.join('\n'));
                  save({ ...workspace, emulator: next });
                }}>
                  {!workspace.emulator.id && <option value="">Custom</option>}
                  {info_!.emulators.map(x => <option key={x.id} value={x.id}>{x.name}</option>)}
                </select>
              </>
            )}
            <PathField label="Program" value={workspace.emulator.program} file={path} title="Choose the emulator"
              filters={[{ label: 'Programs', extensions: ['exe'] }]}
              onChange={program => save({ ...workspace, emulator: { ...workspace.emulator, program: program ?? '' } })} />
            <label>Arguments</label>
            <div>
              <textarea className="input ws-args" rows={Math.min(10, Math.max(3, workspace.emulator.args.length))} value={argsText} spellCheck={false}
                onChange={e => setArgsText(e.target.value)}
                onBlur={() => save({ ...workspace, emulator: { ...workspace.emulator, args: argsText.split('\n').map(a => a.trim()).filter(Boolean) } })} />
              <div className="muted form-help">One per line. ${'{game}'}, ${'{bios}'}, ${'{nvram}'}, ${'{firmware:<name>}'} and ${'{workspaceDir}'} come from this workspace; ${'{portFile}'} is where the emulator reports its debug port.</div>
            </div>
          </div>
        </section>

        <section className="account-card">
          <header><Codicon name="game" /><h2>Game and firmware</h2></header>
          <div className="form-grid">
            <PathField label="Game" value={workspace.game} file={path} title="Choose the game" filters={gameFilters}
              onChange={game => save({ ...workspace, game })} />
            {firmwareNames.map(name => (
              <PathField key={name} label={name.toUpperCase() === 'BIOS' ? 'BIOS' : name} value={workspace.firmware?.[name]} file={path}
                title={info_?.firmware.find(f => f.name === name)?.title ?? `Choose the ${name}`}
                onChange={value => {
                  const firmware = { ...(workspace.firmware ?? {}) };
                  if (value) { firmware[name] = value; } else { delete firmware[name]; }
                  save({ ...workspace, firmware });
                }} />
            ))}
          </div>
          <p className="muted form-help">BIOS and firmware are never shipped with Code Designer: use dumps from your own console.</p>
        </section>

        <section className="account-card">
          <header><Codicon name="save" /><h2>Memory cards and storage</h2><span className="muted">inserted when the emulator starts</span></header>
          {slots.length === 0 && <p className="muted">None yet. Start the emulator, set up cards in Console Setup, then Save Current Setup.</p>}
          <div className="form-grid">
            {slots.map(slot => (
              <PathField key={slot} label={d?.storage.find(s => s.id === slot)?.name ?? slot} value={workspace.storage?.[slot]} file={path}
                title={`Choose the card for ${slot}`}
                folders={!d || !!d.storage.find(s => s.id === slot)?.formats.some(f => !f.extensions.length)}
                onChange={value => {
                  const storage = { ...(workspace.storage ?? {}) };
                  if (value) { storage[slot] = value; } else { delete storage[slot]; }
                  save({ ...workspace, storage });
                }} />
            ))}
          </div>
        </section>

        <section className="account-card">
          <header><Codicon name="settings-gear" /><h2>Controllers and layout</h2></header>
          <p>
            {Object.keys(workspace.controllers ?? {}).length
              ? `Bindings for ${Object.keys(workspace.controllers ?? {}).join(', ')}, saved here.`
              : 'Default bindings.'}{' '}
            <button className="link-button" disabled={!runningThis} onClick={() => void executeCommand('console.setup', 'controllers')}>Change in Console Setup</button>
            {!runningThis && <span className="muted"> (while it runs)</span>}
          </p>
          <div className="ws-layout">
            <span className="muted">Open after starting:</span>
            {LAYOUT_EDITORS.map(e => (
              <label key={e.id}>
                <input type="checkbox" checked={editorsOpen.has(e.id)} onChange={ev => {
                  const next = new Set(editorsOpen);
                  if (ev.target.checked) { next.add(e.id); } else { next.delete(e.id); }
                  save({ ...workspace, layout: { editors: LAYOUT_EDITORS.map(x => x.id).filter(id => next.has(id)) } });
                }} /> {e.name}
              </label>
            ))}
          </div>
        </section>
        {workspaceConsole(path) !== workspace.console && (
          <p className="muted">This file's extension is for {workspaceConsole(path)}, but it says "{workspace.console}".</p>
        )}
      </div>
    </div>
  );
}

export function renderWorkspace(input: EditorInput) {
  return <WorkspaceForm path={input.resource} />;
}
