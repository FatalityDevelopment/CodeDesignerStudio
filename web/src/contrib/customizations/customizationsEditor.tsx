// Agents & Skills: Claude Code's agents, skills, slash commands, instruction files (CLAUDE.md) and hooks for you and
// for the open folder, with the built-in and plugin ones Claude Code reports listed read-only. New ones start from a template and open
// in the editor; what is here is what the chat uses.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import { registerEditorType } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { dirname, fs } from '../../platform/fileSystem';
import { error } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { capabilities, ensureCapabilities, loadCapabilities } from '../chat/claudeInfo';
import { openFile } from '../files/files';
import { workspaceFolder } from '../files/workspace';
import { HooksPanel } from './hooksPanel';

type FileKind = 'agent' | 'skill' | 'command' | 'instructions';
type Kind = FileKind | 'hooks';

interface Customization { kind: FileKind; scope: 'user' | 'project'; name: string; description: string; path: string; model?: string }

const TABS: Array<{ kind: Kind; title: string; icon: string; blurb: string }> = [
  { kind: 'agent', title: 'Agents', icon: 'hubot', blurb: 'Specialists Claude can hand work to, or that a chat can run as. Each has its own instructions, tools and model.' },
  { kind: 'skill', title: 'Skills', icon: 'lightbulb', blurb: 'Know-how Claude loads when a task matches its description; also run as /name in the chat.' },
  { kind: 'command', title: 'Commands', icon: 'terminal', blurb: 'Saved prompts you run as /name in the chat; $ARGUMENTS is what you type after the name.' },
  { kind: 'instructions', title: 'Instructions', icon: 'book', blurb: 'CLAUDE.md files: what Claude should know in every conversation, for you or for this folder.' },
  { kind: 'hooks', title: 'Hooks', icon: 'symbol-event', blurb: 'Shell commands Claude Code runs at points of a conversation: to check a command before it runs, format a file Claude edited, or notify you when it stops.' },
];

const NOUN: Record<FileKind, string> = { agent: 'Agent', skill: 'Skill', command: 'Command', instructions: 'Instructions' };

function NewForm({ kind, onCreated, onCancel }: { kind: FileKind; onCreated: (path: string) => void; onCancel: () => void }) {
  const folder = workspaceFolder();
  const [scope, setScope] = useState<'user' | 'project'>(folder ? 'project' : 'user');
  const [name, setName] = useState('');
  const [description, setDescription] = useState('');
  const create = async () => {
    const res = await fetch('/api/claude/customizations/create', { method: 'POST', body: JSON.stringify({ kind, scope, cwd: folder, name, description }) });
    const body = await res.json();
    if (!res.ok) { error(body.error); return; }
    onCreated(body.path);
  };
  return (
    <div className="mcp-add">
      <h3>New {kind === 'instructions' ? 'instructions file' : NOUN[kind].toLowerCase()}</h3>
      <div className="form-grid">
        <label>For</label>
        <select className="select" value={scope} onChange={e => setScope(e.target.value as 'user' | 'project')}>
          <option value="user">You, in every folder</option>
          <option value="project" disabled={!folder}>This folder (shared with the repository)</option>
        </select>
        {kind !== 'instructions' && (
          <>
            <label>Name</label>
            <input className="input" value={name} onChange={e => setName(e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, '-'))} placeholder="mips-reviewer" spellCheck={false} />
            <label>Description</label>
            <input className="input" value={description} onChange={e => setDescription(e.target.value)}
              placeholder={kind === 'agent' ? 'Reviews MIPS assembly for timing and hazard bugs' : kind === 'command' ? 'Explain the selected function' : 'How to port cheat codes between game versions'} />
          </>
        )}
      </div>
      <div className="account-buttons">
        <button className="button" disabled={kind !== 'instructions' && (!name || !description.trim())} onClick={() => void create()}>Create and Edit</button>
        <button className="button secondary" onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
}

function CustomizationsEditor() {
  const folder = workspaceFolder();
  const caps = capabilities();
  const [tab, setTab] = useState<Kind>('agent');
  const [items, setItems] = useState<Customization[] | null>(null);
  const [creating, setCreating] = useState(false);
  const [hookCount, setHookCount] = useState<number | null>(null);
  const load = async () => {
    try { setItems(await (await fetch(`/api/claude/customizations?${new URLSearchParams({ cwd: folder ?? '' })}`)).json()); }
    catch { setItems([]); }
  };
  useEffect(() => { void load(); }, [folder]);
  useEffect(ensureCapabilities, []);
  if (!items) { return <div className="editor-loading" />; }

  const mine = items.filter(i => i.kind === tab);
  const ownNames = new Set(mine.map(i => i.name));
  // Claude Code's own and plugins' agents and skills, which are not files here.
  const others = tab === 'agent'
    ? (caps?.agents ?? []).filter(a => !ownNames.has(a.name)).map(a => ({ name: a.name, description: a.description, model: a.model }))
    : tab === 'skill'
      ? (caps?.commands ?? []).filter(c => !c.builtin && !ownNames.has(c.name)).map(c => ({ name: c.name, description: c.description, model: undefined }))
      : [];
  const current = TABS.find(t => t.kind === tab)!;

  const remove = async (item: Customization) => {
    const target = item.kind === 'skill' ? dirname(item.path) : item.path;
    if (!(await confirm(`Delete ${item.kind === 'instructions' ? item.path : `the ${item.kind} '${item.name}'`}?`, `${target} is permanently deleted.`, 'Delete'))) { return; }
    try { await fs.delete(target); } catch (err) { error((err as Error).message); }
    void load();
    void loadCapabilities(true);
  };

  return (
    <div className="accounts">
      <div className="accounts-inner wide">
        <div className="mcp-title">
          <h1>Agents &amp; Skills</h1>
          <button className="button secondary" onClick={() => { void load(); void loadCapabilities(true); }}><Codicon name="refresh" /> Refresh</button>
          <button className="button" onClick={() => setCreating(true)}><Codicon name="add" /> {tab === 'hooks' ? 'Add Hook' : `New ${NOUN[tab]}`}</button>
        </div>
        <div className="custom-tabs" role="tablist">
          {TABS.map(t => (
            <button key={t.kind} role="tab" aria-selected={tab === t.kind} className={`custom-tab${tab === t.kind ? ' active' : ''}`}
              onClick={() => { setTab(t.kind); setCreating(false); }}>
              <Codicon name={t.icon} /> {t.title} <span className="muted">{t.kind === 'hooks' ? (hookCount ?? '') : items.filter(i => i.kind === t.kind).length}</span>
            </button>
          ))}
        </div>
        <p className="accounts-intro">{current.blurb}</p>
        {tab === 'hooks' && <HooksPanel adding={creating} setAdding={setCreating} onCount={setHookCount} />}
        {tab !== 'hooks' && creating && <NewForm kind={tab} onCancel={() => setCreating(false)}
          onCreated={path => { setCreating(false); void load(); void loadCapabilities(true); openFile(path, { pinned: true }); }} />}
        {tab !== 'hooks' && (['project', 'user'] as const).map(scope => {
          const list = mine.filter(i => i.scope === scope);
          if (scope === 'project' && !folder) { return null; }
          return (
            <section key={scope} className="account-card">
              <header><h2>{scope === 'user' ? 'Yours (every folder)' : 'This folder'}</h2></header>
              {list.length === 0 && <p className="muted">None yet.</p>}
              {list.map(item => (
                <div key={item.path} className="custom-item">
                  <Codicon name={current.icon} />
                  <div className="custom-item-text">
                    <div className="custom-item-name">{item.name}{item.model && <span className="muted"> · {item.model}</span>}</div>
                    <div className="muted custom-item-description">{item.description}</div>
                  </div>
                  <button className="action" title="Edit" onClick={() => openFile(item.path, { pinned: true })}><Codicon name="edit" /></button>
                  <button className="action" title="Delete" onClick={() => void remove(item)}><Codicon name="trash" /></button>
                </div>
              ))}
            </section>
          );
        })}
        {others.length > 0 && (
          <section className="account-card">
            <header><h2>Built in and from plugins</h2><span className="muted">Read only</span></header>
            {others.map(o => (
              <div key={o.name} className="custom-item">
                <Codicon name={current.icon} />
                <div className="custom-item-text">
                  <div className="custom-item-name">{o.name}{o.model && <span className="muted"> · {o.model}</span>}</div>
                  <div className="muted custom-item-description">{o.description}</div>
                </div>
              </div>
            ))}
          </section>
        )}
      </div>
    </div>
  );
}

export function activateCustomizations(): void {
  registerEditorType({ typeId: 'workbench.customizations', render: () => <CustomizationsEditor /> });
  registerCommand({
    id: 'workbench.action.chat.customizations', title: 'Agents & Skills', category: 'Chat',
    run: () => editors.openEditor({ typeId: 'workbench.customizations', resource: 'customizations', title: 'Agents & Skills', icon: 'hubot' }),
  });
}
