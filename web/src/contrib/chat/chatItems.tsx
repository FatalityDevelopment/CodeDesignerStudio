// How each chat item reads in the panel, after VS Code's chat: Markdown replies with actions on code blocks (copy,
// insert at the cursor, run in the terminal), tool cards, approval cards, the plan (todo list), Claude's thinking,
// hook runs, the changed-files card with Keep / Undo and diffs, and the end-of-turn line with tokens.

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { confirm } from '../../platform/dialogs';
import { basename, relativePath } from '../../platform/fileSystem';
import { info } from '../../platform/notifications';
import { activeCode, openFile } from '../files/files';
import { workspaceFolder } from '../files/workspace';
import { colorize, renderMarkdown, toSafeHtml } from '../markdown/markdownPreview';
import { newTerminal } from '../terminal/terminalView';
import { activeChatId, answerPermission, keepEdits, restoreTo, undoEdits, type ChatItem } from './chatService';
import { openChatDiff } from './chatDiff';
import { describeTool, editDiff, permissionQuestion } from './toolDisplay';
import { formatTokens } from './usage';
import { openUsage } from './usageEditor';

const SHELL_LANGUAGES = new Set(['', 'sh', 'bash', 'shell', 'powershell', 'ps1', 'pwsh', 'cmd', 'bat', 'console']);

/** Inserts text at the cursor of the active code editor (replacing its selection), as VS Code's "Insert at Cursor". */
function insertAtCursor(text: string): void {
  const code = activeCode();
  if (!code) { info('Open a file to insert the code into.'); return; }
  const selection = code.editor.getSelection();
  if (!selection) { return; }
  code.editor.executeEdits('chat', [{ range: selection, text, forceMoveMarkers: true }]);
  code.editor.focus();
}

/** Adds Copy / Insert / Run buttons to each code block once rendered. */
function decorateCodeBlocks(root: HTMLElement): void {
  for (const pre of root.querySelectorAll<HTMLPreElement>('pre.md-code')) {
    if (pre.querySelector('.code-actions')) { continue; }
    const lang = pre.querySelector('code')?.dataset.lang?.toLowerCase() ?? '';
    const bar = document.createElement('div');
    bar.className = 'code-actions';
    const actions: Array<[string, string, string]> = [['copy', 'copy', 'Copy'], ['insert', 'insert', 'Insert at Cursor']];
    if (SHELL_LANGUAGES.has(lang)) { actions.push(['run', 'terminal', 'Run in Terminal']); }
    for (const [action, icon, title] of actions) {
      const b = document.createElement('button');
      b.className = 'action';
      b.dataset.action = action;
      b.title = title;
      b.innerHTML = `<i class="codicon codicon-${icon}"></i>`;
      bar.appendChild(b);
    }
    pre.appendChild(bar);
  }
}

export function Markdown({ text }: { text: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const html = useMemo(() => toSafeHtml(renderMarkdown(text, false), workspaceFolder() ?? '/'), [text]);
  useEffect(() => {
    const el = ref.current;
    if (!el) { return; }
    let cancelled = false;
    // Colorizing while text still streams would redo it on every chunk; wait for a pause.
    const timer = setTimeout(() => { void colorize(el, () => cancelled).then(() => { if (!cancelled) { decorateCodeBlocks(el); } }); }, 250);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [html]);
  return (
    <div className="markdown-body chat-markdown" ref={ref} dangerouslySetInnerHTML={{ __html: html }}
      onClick={e => {
        const target = e.target as HTMLElement;
        const button = target.closest<HTMLButtonElement>('.code-actions button');
        if (button) {
          const code = button.closest('pre')?.querySelector('code')?.textContent ?? '';
          if (button.dataset.action === 'copy') { void navigator.clipboard?.writeText(code); info('Copied.'); }
          else if (button.dataset.action === 'insert') { insertAtCursor(code); }
          else if (button.dataset.action === 'run') { void newTerminal(undefined, undefined, code.trim()); }
          return;
        }
        const link = target.closest('a');
        const href = link?.getAttribute('href');
        if (!link || !href) { return; }
        e.preventDefault();
        if (/^(https?:|mailto:)/i.test(href)) { window.open(href, '_blank', 'noopener,noreferrer'); }
      }} />
  );
}

/** TodoWrite: Claude's plan as a checklist, as VS Code's chat shows its todo list. */
function TodoList({ input }: { input: unknown }) {
  const todos = ((input as { todos?: unknown })?.todos ?? []) as Array<{ content?: string; activeForm?: string; status?: string }>;
  if (!Array.isArray(todos) || !todos.length) { return null; }
  const done = todos.filter(t => t.status === 'completed').length;
  return (
    <div className="chat-todos">
      <div className="chat-todos-title"><Codicon name="checklist" /> Plan <span className="muted">{done}/{todos.length}</span></div>
      <ul>
        {todos.map((t, i) => (
          <li key={i} className={t.status ?? 'pending'}>
            <Codicon name={t.status === 'completed' ? 'pass-filled' : t.status === 'in_progress' ? 'circle-large-filled' : 'circle-large'} />
            <span>{t.status === 'in_progress' ? (t.activeForm ?? t.content) : t.content}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function ToolCard({ item }: { item: Extract<ChatItem, { kind: 'tool' }> }) {
  const [open, setOpen] = useState(false);
  if (item.name === 'TodoWrite') { return <TodoList input={item.input} />; }
  const d = describeTool(item.name, item.input);
  const diff = item.name === 'Edit' || item.name === 'MultiEdit' || item.name === 'Write' ? editDiff(item.input) : null;
  const status = item.status === 'running' ? 'loading codicon-modifier-spin' : item.status === 'error' ? 'error' : 'check';
  // Claude Code answers a denied approval with "The user declined this action."
  const denied = item.status === 'error' && /declined|denied|rejected|doesn't want to proceed/i.test(item.result ?? '');
  return (
    <div className={`chat-tool ${item.status}${item.parent ? ' nested' : ''}`}>
      <button className="chat-tool-header" onClick={() => setOpen(!open)} aria-expanded={open}>
        <Codicon name={open ? 'chevron-down' : 'chevron-right'} />
        <Codicon name={d.icon} />
        {/* "Wrote" would say it happened: a tool that did not run goes by its name ("Write new.txt · denied"). */}
        <span className="chat-tool-verb">{item.status === 'error' && !item.name.startsWith('mcp__') ? item.name : d.verb}</span>
        {d.target && <code className="chat-tool-target" title={d.target}>{d.target}</code>}
        {item.status === 'error' && <span className="chat-tool-failed">{denied ? 'denied' : 'failed'}</span>}
        {!!item.resultTokens && item.resultTokens >= 50 && (
          <span className={`chat-tool-tokens${item.resultTokens >= 10_000 ? ' large' : ''}`} title="About how many tokens the result added to the context">≈{formatTokens(item.resultTokens)}</span>
        )}
        <Codicon name={status} className="chat-tool-status" />
      </button>
      {d.path && item.status !== 'error' && (item.name !== 'Read' || open) && (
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

function Thinking({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="chat-thinking">
      <button className="chat-thinking-header" onClick={() => setOpen(!open)} aria-expanded={open}>
        <Codicon name={open ? 'chevron-down' : 'chevron-right'} /> Thinking
      </button>
      {open && <div className="chat-thinking-body">{text}</div>}
    </div>
  );
}

function HookCard({ item }: { item: Extract<ChatItem, { kind: 'hook' }> }) {
  const [open, setOpen] = useState(item.status === 'error');
  return (
    <div className={`chat-hook ${item.status}`}>
      <button className="chat-tool-header" onClick={() => setOpen(!open)} disabled={!item.output}>
        <Codicon name="symbol-event" />
        <span>{item.event} hook</span>
        <code className="chat-tool-target" title={item.name}>{item.name}</code>
        <Codicon name={item.status === 'running' ? 'loading codicon-modifier-spin' : item.status === 'error' ? 'error' : 'check'} className="chat-tool-status" />
      </button>
      {open && item.output && <pre className="chat-hook-output">{item.output}</pre>}
    </div>
  );
}

/** The files a turn changed, each with Keep / Undo and its diff, as VS Code's chat edits. */
function EditsCard({ item }: { item: Extract<ChatItem, { kind: 'edits' }> }) {
  const folder = workspaceFolder();
  const pending = item.files.filter(f => f.status === 'changed').length;
  const label = (path: string) => (folder ? relativePath(path, folder) : path);
  return (
    <div className="chat-edits">
      <div className="chat-edits-header">
        <Codicon name="files" />
        <span>{item.files.length} file{item.files.length === 1 ? '' : 's'} changed</span>
        {pending > 0 && (
          <span className="chat-edits-all">
            <button className="button" onClick={() => keepEdits(item.turn)}>Keep</button>
            <button className="button secondary" onClick={() => undoEdits(item.turn)}>Undo</button>
          </span>
        )}
      </div>
      {item.files.map(f => (
        <div key={f.path} className={`chat-edit-file ${f.status}`}>
          <button className="chat-edit-name" title={`${f.path}\nClick to see the changes`} onClick={() => openChatDiff(activeChatId(), item.turn, f.path)}>
            <Codicon name={f.created ? 'new-file' : 'diff'} />
            <span className="chat-edit-base">{basename(f.path)}</span>
            <span className="muted chat-edit-dir">{label(f.path).replace(/[^/\\]*$/, '')}</span>
          </button>
          {f.status === 'changed' ? (
            <span className="chat-edit-actions">
              <button className="action" title="Keep" onClick={() => keepEdits(item.turn, f.path)}><Codicon name="check" /></button>
              <button className="action" title="Undo" onClick={() => undoEdits(item.turn, f.path)}><Codicon name="discard" /></button>
            </span>
          ) : <span className="muted chat-edit-state">{f.status === 'kept' ? 'Kept' : 'Undone'}</span>}
        </div>
      ))}
    </div>
  );
}

function UserMessage({ item, canRestore }: { item: Extract<ChatItem, { kind: 'user' }>; canRestore: boolean }) {
  return (
    <div className="chat-user">
      {canRestore && (
        <button className="action chat-restore" title="Restore files to before this message"
          onClick={async () => {
            if (await confirm('Restore files to before this message?', 'Every file Claude changed since then goes back to how it was. The conversation stays.', 'Restore')) {
              restoreTo(item.id);
            }
          }}>
          <Codicon name="history" />
        </button>
      )}
      <div className="chat-user-bubble">{item.text}</div>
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

export function Item({ item, changedUserItems }: { item: ChatItem; changedUserItems: Set<string> }) {
  switch (item.kind) {
    case 'user': return <UserMessage item={item} canRestore={changedUserItems.has(item.id)} />;
    case 'text': return item.text ? <div className={`chat-text${item.parent ? ' nested' : ''}`}><Markdown text={item.text} /></div> : null;
    case 'thinking': return item.text.trim() ? <Thinking text={item.text} /> : null;
    case 'tool': return <ToolCard item={item} />;
    case 'permission': return <PermissionCard item={item} />;
    case 'hook': return <HookCard item={item} />;
    case 'edits': return <EditsCard item={item} />;
    case 'notice': return item.level === 'error'
      ? <ErrorNotice text={item.text} />
      : <div className="chat-notice info"><Codicon name="info" /><span>{item.text}</span></div>;
    case 'result': {
      if (item.isError) { return <ErrorNotice text={item.text ?? 'The request failed.'} />; }
      const cached = item.inputTokens && item.cacheReadTokens ? ` (${Math.round((item.cacheReadTokens / item.inputTokens) * 100)}% cached)` : '';
      const parts = [
        item.durationMs ? `${(item.durationMs / 1000).toFixed(1)}s` : '',
        item.inputTokens !== undefined ? `${formatTokens(item.inputTokens)} in${cached} · ${formatTokens(item.outputTokens ?? 0)} out` : '',
        item.contextTokens !== undefined ? `context ${formatTokens(item.contextTokens)}${item.contextWindow ? ` / ${formatTokens(item.contextWindow)}` : ''}` : '',
        getSetting<string>('chat.claude.account') === 'apiKey' && item.costUsd !== undefined ? `$${item.costUsd.toFixed(4)}` : '',
      ].filter(Boolean);
      const split = item.uncachedTokens !== undefined
        ? `\nUncached ${item.uncachedTokens.toLocaleString()} · cache read ${(item.cacheReadTokens ?? 0).toLocaleString()} · cache write ${(item.cacheWriteTokens ?? 0).toLocaleString()}`
        : '';
      return (
        <button className="chat-result" onClick={openUsage}
          title={`This turn: time, tokens read (cache included) and written, and the context after it.${split}\nClick for Token Usage`}>
          {parts.join(' · ')}
        </button>
      );
    }
  }
}
