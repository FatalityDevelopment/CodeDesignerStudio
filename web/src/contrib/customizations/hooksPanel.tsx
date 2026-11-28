// The Hooks tab of Agents & Skills: the shell commands Claude Code runs at points of a conversation (before a tool
// runs, after it, when a prompt is sent, when Claude stops...), from its settings files, with a form to add one.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { confirm } from '../../platform/dialogs';
import { error } from '../../platform/notifications';
import { openFile } from '../files/files';
import { workspaceFolder } from '../files/workspace';

type Scope = 'user' | 'project' | 'local';

interface Hook { scope: Scope; event: string; matcher: string; command: string; timeout?: number; group: number; index: number; path: string }

const SCOPES: Array<[Scope, string]> = [
  ['user', 'You, in every folder (~/.claude/settings.json)'],
  ['project', 'This folder, shared (.claude/settings.json)'],
  ['local', 'This folder, this machine only (.claude/settings.local.json)'],
];

/** What each event is for, and whether its matcher picks tools. */
export const EVENT_HELP: Record<string, { text: string; tools?: boolean }> = {
  PreToolUse: { text: 'Before a tool runs. Exit code 2 blocks it and tells Claude why (stderr).', tools: true },
  PostToolUse: { text: 'After a tool ran, e.g. to format an edited file.', tools: true },
  UserPromptSubmit: { text: 'When you send a message, before Claude sees it.' },
  Stop: { text: 'When Claude finishes answering.' },
  SubagentStop: { text: 'When a subagent finishes.' },
  SessionStart: { text: 'When a chat starts or resumes; its output is added as context.' },
  SessionEnd: { text: 'When a chat ends.' },
  Notification: { text: 'When Claude Code sends a notification (waiting for approval, idle).' },
  PreCompact: { text: 'Before a long conversation is summarized.' },
};

function AddForm({ events, onAdded, onCancel }: { events: string[]; onAdded: () => void; onCancel: () => void }) {
  const folder = workspaceFolder();
  const [scope, setScope] = useState<Scope>(folder ? 'local' : 'user');
  const [event, setEvent] = useState(events[0] ?? 'PreToolUse');
  const [matcher, setMatcher] = useState('');
  const [command, setCommand] = useState('');
  const [timeout, setTimeoutText] = useState('');
  const help = EVENT_HELP[event];
  const add = async () => {
    const res = await fetch('/api/claude/hooks/add', {
      method: 'POST',
      body: JSON.stringify({ scope, cwd: folder, event, matcher: help?.tools ? matcher : '', command, timeout: timeout ? Number(timeout) : undefined }),
    });
    const body = await res.json();
    if (!res.ok) { error(body.error); return; }
    onAdded();
  };
  return (
    <div className="mcp-add">
      <h3>New hook</h3>
      <div className="form-grid">
        <label>For</label>
        <select className="select" value={scope} onChange={e => setScope(e.target.value as Scope)}>
          {SCOPES.map(([s, label]) => <option key={s} value={s} disabled={s !== 'user' && !folder}>{label}</option>)}
        </select>
        <label>When</label>
        <div>
          <select className="select" value={event} onChange={e => setEvent(e.target.value)}>
            {events.map(ev => <option key={ev} value={ev}>{ev}</option>)}
          </select>
          {help && <div className="muted form-help">{help.text}</div>}
        </div>
        {help?.tools && (
          <>
            <label>Tools</label>
            <div>
              <input className="input" value={matcher} onChange={e => setMatcher(e.target.value)} placeholder="Edit|Write  (empty: every tool)" spellCheck={false} />
              <div className="muted form-help">A tool name or a regular expression, e.g. <code>Bash</code>, <code>Edit|Write</code>, <code>mcp__ps2__.*</code>.</div>
            </div>
          </>
        )}
        <label>Command</label>
        <div>
          <input className="input mono" value={command} onChange={e => setCommand(e.target.value)} placeholder="powershell -File .claude/hooks/check.ps1" spellCheck={false} />
          <div className="muted form-help">Runs in a shell with the event as JSON on stdin.</div>
        </div>
        <label>Timeout (s)</label>
        <input className="input" value={timeout} onChange={e => setTimeoutText(e.target.value.replace(/\D/g, ''))} placeholder="60" />
      </div>
      <div className="account-buttons">
        <button className="button" disabled={!command.trim()} onClick={() => void add()}>Add Hook</button>
        <button className="button secondary" onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
}

export function HooksPanel({ adding, setAdding, onCount }: { adding: boolean; setAdding: (v: boolean) => void; onCount: (n: number) => void }) {
  const folder = workspaceFolder();
  const [data, setData] = useState<{ hooks: Hook[]; errors: string[]; events: string[] } | null>(null);
  const load = async () => {
    try {
      const d = await (await fetch(`/api/claude/hooks?${new URLSearchParams({ cwd: folder ?? '' })}`)).json();
      setData(d);
      onCount(d.hooks.length);
    } catch { setData({ hooks: [], errors: ['The Code Designer server did not answer.'], events: Object.keys(EVENT_HELP) }); }
  };
  useEffect(() => { void load(); }, [folder]);
  if (!data) { return <div className="editor-loading" />; }

  const remove = async (h: Hook) => {
    if (!(await confirm(`Remove the ${h.event} hook?`, `${h.command}\n\nIt is removed from ${h.path}.`, 'Remove'))) { return; }
    const res = await fetch('/api/claude/hooks/remove', { method: 'POST', body: JSON.stringify({ scope: h.scope, cwd: folder, event: h.event, group: h.group, index: h.index }) });
    if (!res.ok) { error((await res.json()).error); }
    void load();
  };

  return (
    <>
      {adding && <AddForm events={data.events} onCancel={() => setAdding(false)} onAdded={() => { setAdding(false); void load(); }} />}
      {data.errors.map(e => <div key={e} className="chat-notice error"><Codicon name="error" /><span>{e}</span></div>)}
      {SCOPES.map(([scope, label]) => {
        if (scope !== 'user' && !folder) { return null; }
        const list = data.hooks.filter(h => h.scope === scope);
        const file = list[0]?.path;
        return (
          <section key={scope} className="account-card">
            <header><h2>{label}</h2>{file && <button className="link-button" onClick={() => openFile(file, { pinned: true })}>Open file</button>}</header>
            {list.length === 0 && <p className="muted">None.</p>}
            {list.map(h => (
              <div key={`${h.event}:${h.group}:${h.index}`} className="custom-item">
                <Codicon name="symbol-event" />
                <div className="custom-item-text">
                  <div className="custom-item-name">{h.event}{h.matcher && <span className="muted"> · {h.matcher}</span>}{h.timeout && <span className="muted"> · {h.timeout}s</span>}</div>
                  <code className="custom-item-description">{h.command}</code>
                </div>
                <button className="action" title="Open the settings file" onClick={() => openFile(h.path, { pinned: true })}><Codicon name="go-to-file" /></button>
                <button className="action" title="Remove" onClick={() => void remove(h)}><Codicon name="trash" /></button>
              </div>
            ))}
          </section>
        );
      })}
    </>
  );
}
