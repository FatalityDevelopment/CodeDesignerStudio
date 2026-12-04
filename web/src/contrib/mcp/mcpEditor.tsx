// MCP Servers: every server the chat can use, by scope, each with a live status (Claude Code's registry, checked
// by connecting the way a client does), its tools, and a form to register a local command or a URL. Servers are
// registered in Claude Code's own configuration, so the `claude` command sees them too.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import { getSetting, updateSetting } from '../../platform/configuration';
import { disabledMcpServers } from '../chat/chatService';
import { connectedEmulator } from '../console/consoleService';
import { emulatorMcpServers } from '../../platform/consoles';
import { registerEditorType } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { error, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { workspaceFolder } from '../files/workspace';

type Scope = 'user' | 'local' | 'project';

interface Server {
  name: string;
  scope: Scope | 'app';
  type: 'stdio' | 'http' | 'sse';
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  headers?: Record<string, string>;
  /** A server Code Designer starts itself, checked by name rather than by its command line. */
  builtin?: 'studio';
  /** What a built-in server is for. */
  description?: string;
}

interface Health {
  status: 'connected' | 'failed' | 'needs-auth';
  serverName?: string;
  serverVersion?: string;
  tools: Array<{ name: string; description: string }>;
  error?: string;
  ms: number;
}

const SCOPES: Array<{ id: Server['scope']; title: string; note: string }> = [
  { id: 'app', title: 'Code Designer', note: 'Added to every chat by Code Designer itself.' },
  { id: 'user', title: 'User', note: 'Your servers, in every folder (Claude Code\'s user scope).' },
  { id: 'local', title: 'This folder (private)', note: 'Only in the open folder, not shared (Claude Code\'s local scope).' },
  { id: 'project', title: 'This folder (shared)', note: 'In the open folder\'s .mcp.json, shared with the repository.' },
];

/**
 * Splits a command line into arguments, keeping quoted parts together. Backslashes are path separators (Windows),
 * so inside double quotes only `\"` is an escape.
 */
export function splitArgs(line: string): string[] {
  const out: string[] = [];
  const re = /"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line))) { out.push(m[1] !== undefined ? m[1].replace(/\\"/g, '"') : m[2] ?? m[3]); }
  return out;
}

/** `KEY=value` lines to a record; lines without `=` are skipped. */
export function parsePairs(text: string, separator: '=' | ':'): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of text.split(/\r?\n/)) {
    const at = line.indexOf(separator);
    if (at > 0) { out[line.slice(0, at).trim()] = line.slice(at + 1).trim(); }
  }
  return out;
}

/**
 * The servers Code Designer gives every chat itself: studio (the workbench: what is on screen, clicking and typing,
 * commands, editors, the emulator's devices and media; started by the Studio server) and each set-up emulator's
 * debugger (ps2emulator, ndsemulator: the MCP server its pack declares).
 */
async function builtInServers(): Promise<Server[]> {
  const out: Server[] = [];
  try {
    const { studio } = await (await fetch('/api/mcp/builtin')).json() as { studio: { command: string; args: string[] } | null };
    if (studio) {
      out.push({
        name: 'studio', scope: 'app', type: 'stdio', command: studio.command, args: studio.args, builtin: 'studio',
        description: "Code Designer itself: the AI reads the screen, clicks, types, runs commands and opens editors, and works with the emulator's memory cards, hard disk and accessories.",
      });
    }
  } catch { /* the server is down: the checks say so */ }
  for (const server of emulatorMcpServers(connectedEmulator())) {
    out.push({
      name: server.name, scope: 'app', type: 'stdio', command: server.command, args: server.args,
      description: server.description ?? "The emulator's debugger: pause and step, memory, registers, disassembly, breakpoints, the controller, screenshots.",
    });
  }
  return out;
}

async function check(server: Server): Promise<Health> {
  const body = server.builtin
    ? { builtin: server.builtin }
    : server.scope === 'app'
    ? { server: { name: server.name, type: server.type, command: server.command, args: server.args } }
    : { name: server.name, scope: server.scope, cwd: workspaceFolder() };
  try {
    const res = await fetch('/api/mcp/check', { method: 'POST', body: JSON.stringify(body) });
    const answer = await res.json();
    return res.ok ? answer : { status: 'failed', tools: [], error: answer.error ?? `HTTP ${res.status}`, ms: 0 };
  } catch {
    return { status: 'failed', tools: [], error: 'The Code Designer server is not running.', ms: 0 };
  }
}

function StatusDot({ health }: { health: Health | 'checking' | undefined }) {
  if (health === 'checking' || health === undefined) { return <span className="mcp-status checking"><Codicon name="loading" className="codicon-modifier-spin" /> Checking</span>; }
  const label = { connected: 'Connected', failed: 'Failed', 'needs-auth': 'Needs sign-in' }[health.status];
  return <span className={`mcp-status ${health.status}`}><span className="mcp-dot" /> {label}</span>;
}

/** Switches a server in or out of new chats (chat.disabledMcpServers). */
async function setInChat(name: string, on: boolean): Promise<void> {
  const off = disabledMcpServers().filter(n => n !== name);
  await updateSetting('chat.disabledMcpServers', on ? (off.length ? off : undefined) : [...off, name]);
}

function ServerRow({ server, health, onCheck, onRemove }: { server: Server; health: Health | 'checking' | undefined; onCheck: () => void; onRemove?: () => void }) {
  const [open, setOpen] = useState(false);
  const [inChat, setInChatState] = useState(!disabledMcpServers().includes(server.name));
  const target = server.type === 'stdio' ? [server.command, ...(server.args ?? [])].join(' ') : server.url;
  const h = health !== 'checking' ? health : undefined;
  return (
    <div className={`mcp-server${inChat ? '' : ' off'}`}>
      <div className="mcp-server-main">
        <button className="action" onClick={() => setOpen(!open)} title={open ? 'Hide tools' : 'Show tools'} disabled={!h?.tools.length}>
          <Codicon name={open ? 'chevron-down' : 'chevron-right'} />
        </button>
        <Codicon name={server.type === 'stdio' ? 'terminal' : 'globe'} />
        <div className="mcp-server-text">
          <div className="mcp-server-name">{server.name}
            {h?.serverName && <span className="muted"> {h.serverName}{h.serverVersion ? ` ${h.serverVersion}` : ''}</span>}
            {h?.status === 'connected' && <span className="muted"> · {h.tools.length} tool{h.tools.length === 1 ? '' : 's'} · {h.ms} ms</span>}
          </div>
          {server.description && <div className="mcp-server-description">{server.description}</div>}
          <div className="mcp-server-target" title={target}>{target}</div>
          {h?.error && <div className="mcp-server-error">{h.error}</div>}
          {server.env && Object.keys(server.env).length > 0 && <div className="muted mcp-server-env">env: {Object.keys(server.env).join(', ')}</div>}
        </div>
        <label className="mcp-in-chat" title={inChat ? 'Its tools go to new chats. Clear to keep them out and save tokens.' : 'Kept out of new chats. Check to give them its tools.'}>
          <input type="checkbox" checked={inChat} onChange={e => { const on = e.target.checked; setInChatState(on); void setInChat(server.name, on); }} /> In chat
        </label>
        <StatusDot health={health} />
        <button className="action" title="Check Again" onClick={onCheck}><Codicon name="refresh" /></button>
        {onRemove && <button className="action" title="Remove" onClick={onRemove}><Codicon name="trash" /></button>}
      </div>
      {open && h && (
        <ul className="mcp-tools">
          {h.tools.map(t => <li key={t.name}><code>{t.name}</code><span className="muted">{t.description.split('\n')[0]}</span></li>)}
        </ul>
      )}
    </div>
  );
}

function AddForm({ onAdded, onCancel }: { onAdded: () => void; onCancel: () => void }) {
  const folder = workspaceFolder();
  const [name, setName] = useState('');
  const [scope, setScope] = useState<Scope>('user');
  const [type, setType] = useState<'stdio' | 'http'>('stdio');
  const [command, setCommand] = useState('');
  const [args, setArgs] = useState('');
  const [env, setEnv] = useState('');
  const [url, setUrl] = useState('');
  const [headers, setHeaders] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    try {
      const server = type === 'stdio'
        ? { name, scope, type, command, args: splitArgs(args), env: parsePairs(env, '=') }
        : { name, scope, type, url, headers: parsePairs(headers, ':') };
      const res = await fetch('/api/mcp/add', { method: 'POST', body: JSON.stringify({ server, cwd: folder, claudePath: getSetting<string>('chat.claude.path') }) });
      const body = await res.json();
      if (!res.ok) { error(`The server could not be added: ${body.error}`); return; }
      info(`${name} was added. New chats can use it.`);
      onAdded();
    } finally { setBusy(false); }
  };
  return (
    <div className="mcp-add">
      <h3>Add an MCP server</h3>
      <div className="form-grid">
        <label>Name</label>
        <input className="input" value={name} onChange={e => setName(e.target.value)} placeholder="my-server" spellCheck={false} />
        <label>Scope</label>
        <select className="select" value={scope} onChange={e => setScope(e.target.value as Scope)}>
          <option value="user">User: every folder</option>
          <option value="local" disabled={!folder}>This folder, private</option>
          <option value="project" disabled={!folder}>This folder, shared (.mcp.json)</option>
        </select>
        <label>Transport</label>
        <select className="select" value={type} onChange={e => setType(e.target.value as 'stdio' | 'http')}>
          <option value="stdio">Local command (stdio)</option>
          <option value="http">URL (HTTP)</option>
        </select>
        {type === 'stdio' ? (
          <>
            <label>Command</label>
            <div className="form-row">
              <input className="input" value={command} onChange={e => setCommand(e.target.value)} placeholder="C:\Tools\server.exe or npx" spellCheck={false} />
              <button className="button secondary" onClick={async () => { const p = await showFileDialog({ title: 'Select the server program', key: 'mcp-program', filters: [{ label: 'Programs', extensions: ['exe', 'cmd', 'bat', 'ps1', 'js', 'mjs', 'py'] }] }); if (p) { setCommand(p); } }}>Browse…</button>
            </div>
            <label>Arguments</label>
            <input className="input" value={args} onChange={e => setArgs(e.target.value)} placeholder='mcp --root "C:\My Folder"' spellCheck={false} />
            <label>Environment</label>
            <textarea className="input" rows={2} value={env} onChange={e => setEnv(e.target.value)} placeholder="KEY=value, one per line" spellCheck={false} />
          </>
        ) : (
          <>
            <label>URL</label>
            <input className="input" value={url} onChange={e => setUrl(e.target.value)} placeholder="https://example.com/mcp" spellCheck={false} />
            <label>Headers</label>
            <textarea className="input" rows={2} value={headers} onChange={e => setHeaders(e.target.value)} placeholder="Authorization: Bearer …, one per line" spellCheck={false} />
          </>
        )}
      </div>
      <div className="account-buttons">
        <button className="button" disabled={busy || !name || (type === 'stdio' ? !command : !url)} onClick={() => void submit()}>Add Server</button>
        <button className="button secondary" onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
}

function McpEditor() {
  const folder = workspaceFolder();
  const [servers, setServers] = useState<Server[] | null>(null);
  const [health, setHealth] = useState<Record<string, Health | 'checking'>>({});
  const [adding, setAdding] = useState(false);
  const key = (s: Server) => `${s.scope}:${s.name}`;

  const checkOne = (s: Server) => {
    setHealth(h => ({ ...h, [key(s)]: 'checking' }));
    void check(s).then(result => setHealth(h => ({ ...h, [key(s)]: result })));
  };
  const load = async () => {
    let configured: Server[] = [];
    try { configured = await (await fetch(`/api/mcp/servers?${new URLSearchParams({ cwd: folder ?? '' })}`)).json(); } catch { /* server down */ }
    const all = [...await builtInServers(), ...configured];
    setServers(all);
    all.forEach(checkOne);
  };
  useEffect(() => { void load(); }, [folder]);

  if (!servers) { return <div className="editor-loading" />; }
  return (
    <div className="accounts">
      <div className="accounts-inner wide">
        <div className="mcp-title">
          <h1>MCP Servers</h1>
          <button className="button secondary" onClick={() => servers.forEach(checkOne)}><Codicon name="refresh" /> Check All</button>
          <button className="button" onClick={() => setAdding(true)}><Codicon name="add" /> Add Server</button>
        </div>
        <p className="accounts-intro">Tools the chat can use, as each server reports them. Servers under User and This folder are Claude Code's, so the claude command uses them too.</p>
        {adding && <AddForm onAdded={() => { setAdding(false); void load(); }} onCancel={() => setAdding(false)} />}
        {SCOPES.map(scope => {
          const list = servers.filter(s => s.scope === scope.id);
          if (!list.length && (scope.id === 'app' || ((scope.id === 'local' || scope.id === 'project') && !folder))) { return null; }
          return (
            <section key={scope.id} className="account-card">
              <header><h2>{scope.title}</h2><span className="muted">{scope.note}</span></header>
              {list.length === 0 && <p className="muted">None.</p>}
              {list.map(s => (
                <ServerRow key={key(s)} server={s} health={health[key(s)]} onCheck={() => checkOne(s)}
                  onRemove={s.scope === 'app' ? undefined : async () => {
                    if (!(await confirm(`Remove the MCP server '${s.name}'?`, 'Claude Code stops using it.', 'Remove'))) { return; }
                    const res = await fetch('/api/mcp/remove', { method: 'POST', body: JSON.stringify({ name: s.name, scope: s.scope, cwd: folder, claudePath: getSetting<string>('chat.claude.path') }) });
                    if (!res.ok) { error(`Could not remove ${s.name}: ${(await res.json()).error}`); }
                    void load();
                  }} />
              ))}
            </section>
          );
        })}
        <p className="muted">An emulator's debugger tools appear here once its path is set (Console Setup, or New Console Workspace). Clear In chat on any server to keep its tools out of new chats.</p>
      </div>
    </div>
  );
}

export function activateMcp(): void {
  registerEditorType({ typeId: 'workbench.mcp', render: () => <McpEditor /> });
  registerCommand({
    id: 'workbench.mcp.listServer', title: 'MCP Servers', category: 'Chat',
    run: () => editors.openEditor({ typeId: 'workbench.mcp', resource: 'mcp', title: 'MCP Servers', icon: 'plug' }),
  });
}
