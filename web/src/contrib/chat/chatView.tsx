// The chat panel, as VS Code's chat view: the conversation (Claude's text rendered as Markdown, each tool call a
// collapsible card, approvals with Allow / Always Allow / Deny), and the input with the model, mode and account
// pickers under it.

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { getSetting, updateSetting } from '../../platform/configuration';
import { activeCode, openFile } from '../files/files';
import { colorize, renderMarkdown, toSafeHtml } from '../markdown/markdownPreview';
import {
  answerPermission, chatState, connected, ensureChatOpen, interrupt, items, sendMessage, type ChatItem,
} from './chatService';
import { describeTool, editDiff, permissionQuestion } from './toolDisplay';
import { workspaceFolder } from '../files/workspace';
import { capabilities, ensureCapabilities, modelChoices, skillCommands } from './claudeInfo';

function Markdown({ text }: { text: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const html = useMemo(() => toSafeHtml(renderMarkdown(text, false), workspaceFolder() ?? '/'), [text]);
  useEffect(() => {
    const el = ref.current;
    if (!el) { return; }
    let cancelled = false;
    // Colorizing while text still streams would redo it on every chunk; wait for a pause.
    const timer = setTimeout(() => void colorize(el, () => cancelled), 250);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [html]);
  return (
    <div className="markdown-body chat-markdown" ref={ref} dangerouslySetInnerHTML={{ __html: html }}
      onClick={e => {
        const link = (e.target as HTMLElement).closest('a');
        const href = link?.getAttribute('href');
        if (!link || !href) { return; }
        e.preventDefault();
        if (/^(https?:|mailto:)/i.test(href)) { window.open(href, '_blank', 'noopener,noreferrer'); }
      }} />
  );
}

function ToolCard({ item }: { item: Extract<ChatItem, { kind: 'tool' }> }) {
  const [open, setOpen] = useState(false);
  const d = describeTool(item.name, item.input);
  const diff = item.name === 'Edit' || item.name === 'MultiEdit' || item.name === 'Write' ? editDiff(item.input) : null;
  const status = item.status === 'running' ? 'loading codicon-modifier-spin' : item.status === 'error' ? 'error' : 'check';
  return (
    <div className={`chat-tool ${item.status}${item.parent ? ' nested' : ''}`}>
      <button className="chat-tool-header" onClick={() => setOpen(!open)} aria-expanded={open}>
        <Codicon name={open ? 'chevron-down' : 'chevron-right'} />
        <Codicon name={d.icon} />
        <span className="chat-tool-verb">{d.verb}</span>
        {d.target && <code className="chat-tool-target" title={d.target}>{d.target}</code>}
        <Codicon name={status} className="chat-tool-status" />
      </button>
      {d.path && (item.name !== 'Read' || open) && (
        <button className="link-button chat-tool-open" onClick={() => openFile(d.path!, { pinned: true })}>Open {d.target}</button>
      )}
      {diff && !open && item.status !== 'error' && (
        <pre className="chat-diff">{diff.slice(0, 40).map((l, i) => <div key={i} className={l.kind === '-' ? 'del' : 'add'}>{l.kind} {l.text}</div>)}{diff.length > 40 && <div className="more">… {diff.length - 40} more lines</div>}</pre>
      )}
      {open && (
        <div className="chat-tool-body">
          <div className="chat-tool-label">Input</div>
          <pre>{JSON.stringify(item.input, null, 2)}</pre>
          {item.result !== undefined && <><div className="chat-tool-label">{item.status === 'error' ? 'Error' : 'Output'}</div><pre>{item.result || '(no output)'}</pre></>}
        </div>
      )}
    </div>
  );
}

function PermissionCard({ item }: { item: Extract<ChatItem, { kind: 'permission' }> }) {
  const d = describeTool(item.toolName, item.input);
  const command = (item.input as { command?: unknown } | null)?.command;
  const diff = item.toolName === 'Edit' || item.toolName === 'MultiEdit' || item.toolName === 'Write' ? editDiff(item.input) : null;
  return (
    <div className={`chat-permission ${item.status}`}>
      <div className="chat-permission-question"><Codicon name={d.icon} /> {permissionQuestion(item.toolName, item.input)}</div>
      {typeof command === 'string' && <pre className="chat-command">{command}</pre>}
      {diff && <pre className="chat-diff">{diff.slice(0, 60).map((l, i) => <div key={i} className={l.kind === '-' ? 'del' : 'add'}>{l.kind} {l.text}</div>)}</pre>}
      {item.status === 'pending' ? (
        <div className="chat-permission-buttons">
          <button className="button" onClick={() => answerPermission(item.id, 'allow')}>Allow</button>
          <button className="button secondary" onClick={() => answerPermission(item.id, 'always')}
            title={typeof command === 'string' ? 'Allow this exact command for the rest of this chat' : `Allow ${item.toolName} for the rest of this chat`}>Always Allow</button>
          <button className="button secondary" onClick={() => answerPermission(item.id, 'deny')}>Deny</button>
        </div>
      ) : <div className="chat-permission-answer">{item.status === 'allowed' ? 'Allowed' : 'Denied'}</div>}
    </div>
  );
}

/** Errors about signing in get a way to fix them. */
function ErrorNotice({ text }: { text: string }) {
  const auth = /authenticat|log ?in|sign ?in|api key|oauth|credential/i.test(text);
  return (
    <div className="chat-notice error">
      <Codicon name="error" />
      <span>{text}{auth && <> <button className="link-button" onClick={() => void executeCommand('workbench.action.openAccounts')}>Open Accounts</button></>}</span>
    </div>
  );
}

/** Claude Code prints a failed turn's error as text too; the error notice right after it says the same. */
export function repeatsNextError(item: ChatItem, next: ChatItem | undefined): boolean {
  return item.kind === 'text' && next?.kind === 'result' && next.isError && next.text?.trim() === item.text.trim();
}

function Item({ item }: { item: ChatItem }) {
  switch (item.kind) {
    case 'user': return <div className="chat-user"><div className="chat-user-bubble">{item.text}</div></div>;
    case 'text': return item.text ? <div className={`chat-text${item.parent ? ' nested' : ''}`}><Markdown text={item.text} /></div> : null;
    case 'thinking': return null;
    case 'tool': return <ToolCard item={item} />;
    case 'permission': return <PermissionCard item={item} />;
    case 'notice': return item.level === 'error'
      ? <ErrorNotice text={item.text} />
      : <div className="chat-notice info"><Codicon name="info" /><span>{item.text}</span></div>;
    case 'result': {
      const seconds = item.durationMs ? `${(item.durationMs / 1000).toFixed(1)}s` : '';
      const cost = getSetting<string>('chat.claude.account') === 'apiKey' && item.costUsd !== undefined ? ` · $${item.costUsd.toFixed(4)}` : '';
      if (!item.isError) { return <div className="chat-result">{seconds}{cost}</div>; }
      return <ErrorNotice text={item.text ?? 'The request failed.'} />;
    }
  }
}

const MODES: Array<[string, string]> = [['ask', 'Ask before acting'], ['acceptEdits', 'Accept edits'], ['auto', 'Auto'], ['plan', 'Plan only']];

function Picker({ setting, options, title }: { setting: string; options: Array<[string, string]>; title: string }) {
  return (
    <select className="chat-picker" title={title} aria-label={title} value={getSetting<string>(setting)}
      onChange={e => void updateSetting(setting, e.target.value)}>
      {options.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
    </select>
  );
}

/** Claude Code's models, each shown with the exact model it runs (Opus · claude-opus-5-5). */
function ModelPicker() {
  const current = getSetting<string>('chat.claude.model') || 'default';
  const models = modelChoices(current);
  const chosen = models.find(m => m.value === current);
  return (
    <select className="chat-picker" aria-label="Model" value={current}
      title={chosen ? `${chosen.displayName}: ${chosen.resolvedModel}\n${chosen.description}` : 'Model'}
      onChange={e => void updateSetting('chat.claude.model', e.target.value)}>
      {!models.length && <option value={current}>{current === 'default' ? 'Default model' : current}</option>}
      {models.map(m => <option key={m.value} value={m.value} title={m.description}>{m.displayName} · {m.resolvedModel}</option>)}
    </select>
  );
}

/** The effort levels the chosen model supports (none for models without effort). */
function EffortPicker() {
  const current = getSetting<string>('chat.claude.model') || 'default';
  const levels = modelChoices(current).find(m => m.value === current)?.effortLevels ?? [];
  if (!levels.length) { return null; }
  const effort = getSetting<string>('chat.claude.effort');
  return (
    <select className="chat-picker" aria-label="Effort" title="How hard Claude thinks before answering" value={levels.includes(effort) ? effort : 'default'}
      onChange={e => void updateSetting('chat.claude.effort', e.target.value)}>
      <option value="default">Default effort</option>
      {levels.map(l => <option key={l} value={l}>{l[0].toUpperCase() + l.slice(1)} effort</option>)}
    </select>
  );
}

function AgentPicker() {
  const agents = capabilities()?.agents ?? [];
  const current = getSetting<string>('chat.claude.agent');
  if (!agents.length && !current) { return null; }
  return (
    <select className="chat-picker" aria-label="Agent" title={agents.find(a => a.name === current)?.description ?? 'Run the chat as an agent'} value={current}
      onChange={e => void updateSetting('chat.claude.agent', e.target.value)}>
      <option value="">No agent</option>
      {!agents.some(a => a.name === current) && current && <option value={current}>{current}</option>}
      {agents.map(a => <option key={a.name} value={a.name}>{a.name}</option>)}
    </select>
  );
}

/** The model the chat actually runs and its MCP servers' status, from Claude Code's start-up report. */
function ChatHeader() {
  const state = chatState();
  if (!state?.model && !state?.mcpServers?.length) { return null; }
  const servers = state.mcpServers ?? [];
  const failed = servers.filter(s => s.status !== 'connected');
  return (
    <div className="chat-header">
      {state.model && <span className="chat-header-model" title="The model this chat runs"><Codicon name="sparkle" /> {state.model}</span>}
      {servers.length > 0 && (
        <button className={`chat-header-mcp${failed.length ? ' failed' : ''}`} onClick={() => void executeCommand('workbench.mcp.listServer')}
          title={servers.map(s => `${s.name}: ${s.status}`).join('\n')}>
          <Codicon name="plug" /> {servers.length - failed.length}/{servers.length} MCP
        </button>
      )}
    </div>
  );
}

/** `/` at the start of the message: the skills and commands that match. */
function SlashSuggestions({ text, onPick }: { text: string; onPick: (command: string) => void }) {
  const match = /^\/([\w:-]*)$/.exec(text);
  if (!match) { return null; }
  const found = skillCommands().filter(c => c.name.toLowerCase().startsWith(match[1].toLowerCase())).slice(0, 12);
  if (!found.length) { return null; }
  return (
    <ul className="chat-slash" role="listbox">
      {found.map(c => (
        <li key={c.name} role="option" aria-selected={false} onPointerDown={e => { e.preventDefault(); onPick(c.name); }}>
          <code>/{c.name}</code><span className="muted">{c.description}</span>
        </li>
      ))}
    </ul>
  );
}

function Welcome() {
  return (
    <div className="chat-welcome">
      <Codicon name="sparkle" className="chat-welcome-icon" />
      <h3>Ask Claude</h3>
      <p>Claude works in the open folder: it reads and edits files, runs commands, and with Ps2Emulator connected it can
        drive the debugger. Edits and commands ask for your approval first.</p>
      <p className="chat-welcome-account">
        Using {getSetting<string>('chat.claude.account') === 'apiKey' ? 'your Anthropic API key' : 'your Claude Code sign-in'}.{' '}
        <button className="link-button" onClick={() => void executeCommand('workbench.action.openAccounts')}>Manage accounts</button>
      </p>
    </div>
  );
}

export function ChatView() {
  const list = items();
  const state = chatState();
  const busy = !!state?.busy;
  const [text, setText] = useState('');
  const [withFile, setWithFile] = useState(true);
  const scroller = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const input = useRef<HTMLTextAreaElement>(null);
  const code = activeCode();

  useEffect(ensureChatOpen, []);
  useEffect(ensureCapabilities, []);

  useLayoutEffect(() => {
    if (follow.current && scroller.current) { scroller.current.scrollTop = scroller.current.scrollHeight; }
  }, [list]);

  const last = list[list.length - 1];
  const streaming = last?.kind === 'text';

  const send = () => {
    const message = text.trim();
    if (!message || busy) { return; }
    let full = message;
    if (withFile && code) {
      const sel = code.editor.getSelection();
      const range = sel && !sel.isEmpty() ? ` (lines ${sel.startLineNumber}-${sel.endLineNumber} selected)` : '';
      full += `\n\n[The user is looking at ${code.file.resource}${range}.]`;
    }
    if (sendMessage(full)) { setText(''); follow.current = true; }
  };

  return (
    <div className="chat-view">
      <ChatHeader />
      <div className="chat-list" ref={scroller}
        onScroll={e => { const el = e.currentTarget; follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 30; }}>
        {list.length === 0 ? <Welcome /> : list.map((item, i) => (repeatsNextError(item, list[i + 1]) ? null : <Item key={item.id} item={item} />))}
        {busy && !streaming && <div className="chat-working"><Codicon name="loading" className="codicon-modifier-spin" /> Working…</div>}
      </div>
      <div className="chat-input-area">
        {code && (
          <button className={`chat-context${withFile ? '' : ' off'}`} onClick={() => setWithFile(!withFile)}
            title={withFile ? 'The current file is mentioned with your message. Click to leave it out.' : 'Click to mention the current file with your message.'}>
            <Codicon name={withFile ? 'eye' : 'eye-closed'} />
            <span>{code.input.title}</span>
          </button>
        )}
        <SlashSuggestions text={text} onPick={name => { setText(`/${name} `); input.current?.focus(); }} />
        <div className="chat-input-box">
          <textarea ref={input} className="chat-input" rows={Math.min(8, Math.max(2, text.split('\n').length))} value={text}
            placeholder={connected() ? 'Ask Claude… (Enter to send, Shift+Enter for a new line)' : 'Connecting to the Code Designer server…'}
            disabled={!connected()} spellCheck={false}
            onChange={e => setText(e.target.value)}
            onKeyDown={e => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }} />
          <div className="chat-input-toolbar">
            <ModelPicker />
            <EffortPicker />
            <AgentPicker />
            <Picker setting="chat.claude.permissionMode" options={MODES} title="What Claude may do without asking" />
            <Picker setting="chat.claude.account" options={[['subscription', 'Claude subscription'], ['apiKey', 'API key']]} title="Account" />
            <span className="chat-input-spacer" />
            {busy
              ? <button className="action chat-send" title="Stop" onClick={interrupt}><Codicon name="debug-stop" /></button>
              : <button className="action chat-send" title="Send (Enter)" disabled={!text.trim()} onClick={send}><Codicon name="send" /></button>}
          </div>
        </div>
      </div>
    </div>
  );
}
