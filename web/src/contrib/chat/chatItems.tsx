// How each chat item reads in the panel, after VS Code's chat: Markdown replies with actions on code blocks (copy,
// insert at the cursor, run in the terminal), tool cards, approval cards, the plan (todo list), Claude's thinking,
// hook runs, the changed-files card with Keep / Undo and diffs, and the end-of-turn line with tokens. As Claude Code
// shows them: images (tool results' and the user's) as pictures to open full size, messages waiting in the queue,
// Claude's questions (AskUserQuestion) as choices to answer, and a finished plan (ExitPlanMode) to approve.

import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { getSetting, updateSetting } from '../../platform/configuration';
import { confirm } from '../../platform/dialogs';
import { basename, relativePath } from '../../platform/fileSystem';
import { info } from '../../platform/notifications';
import { activeCode, openFile } from '../files/files';
import { workspaceFolder } from '../files/workspace';
import { colorize, renderMarkdown, toSafeHtml } from '../markdown/markdownPreview';
import { newTerminal } from '../terminal/terminalView';
import { activeChatId, answerPermission, imageUrl, keepEdits, restoreTo, undoEdits, unqueue, type ChatItem } from './chatService';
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

/** An image full size over the workbench; a click or Escape closes it. */
function Lightbox({ src, onClose }: { src: string; onClose: () => void }) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } };
    window.addEventListener('keydown', key, true);
    return () => window.removeEventListener('keydown', key, true);
  }, [onClose]);
  return createPortal(
    <div className="chat-lightbox" role="dialog" aria-label="Image" onClick={onClose}>
      <img src={src} alt="" onClick={e => e.stopPropagation()} />
      <div className="chat-lightbox-bar" onClick={e => e.stopPropagation()}>
        <button className="action" title="Copy the image" onClick={() => void copyImage(src)}><Codicon name="copy" /></button>
        <a className="action" title="Save the image" href={src} download><Codicon name="save" /></a>
        <button className="action" title="Close (Esc)" onClick={onClose}><Codicon name="close" /></button>
      </div>
    </div>,
    document.body,
  );
}

async function copyImage(src: string): Promise<void> {
  try {
    const blob = await (await fetch(src)).blob();
    // The clipboard takes PNG; others are copied as their address.
    if (blob.type === 'image/png' && 'ClipboardItem' in window) { await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]); }
    else { await navigator.clipboard.writeText(new URL(src, location.href).href); }
    info('Copied.');
  } catch { info('The image could not be copied.'); }
}

/** Pictures in a message or a tool's result; each opens full size. */
export function ChatImages({ srcs, className }: { srcs: string[]; className?: string }) {
  const [open, setOpen] = useState<string | null>(null);
  if (!srcs.length) { return null; }
  return (
    <div className={`chat-images${className ? ` ${className}` : ''}`}>
      {srcs.map(src => (
        <button key={src} className="chat-image" title="Open full size" onClick={() => setOpen(src)}>
          <img src={src} alt="" loading="lazy" />
        </button>
      ))}
      {open && <Lightbox src={open} onClose={() => setOpen(null)} />}
    </div>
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
      {item.images && item.images.length > 0 && <ChatImages srcs={item.images.map(imageUrl)} />}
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

interface Question { question: string; header?: string; multiSelect?: boolean; options?: Array<{ label: string; description?: string }> }

/** AskUserQuestion: Claude's questions, each with its choices (one, or several) and room for another answer. */
function QuestionCard({ item }: { item: Extract<ChatItem, { kind: 'permission' }> }) {
  const questions = (((item.input as { questions?: unknown })?.questions ?? []) as Question[]).filter(q => q && typeof q.question === 'string');
  const [picked, setPicked] = useState<Record<string, string[]>>({});
  const [other, setOther] = useState<Record<string, string>>({});
  const answerOf = (q: Question) => (other[q.question]?.trim() ? [...(picked[q.question] ?? []), other[q.question].trim()] : picked[q.question] ?? []).join(', ');
  const complete = questions.every(q => answerOf(q));
  const choose = (q: Question, label: string) => setPicked(p => {
    const now = p[q.question] ?? [];
    return { ...p, [q.question]: q.multiSelect ? (now.includes(label) ? now.filter(l => l !== label) : [...now, label]) : [label] };
  });
  const submit = () => answerPermission(item.id, 'allow', { answers: Object.fromEntries(questions.map(q => [q.question, answerOf(q)])) });
  if (item.status !== 'pending') {
    return (
      <div className={`chat-question ${item.status}`}>
        {questions.map(q => (
          <div key={q.question} className="chat-question-done">
            <Codicon name="question" /> <span className="muted">{q.question}</span> <b>{item.answers?.[q.question] ?? (item.status === 'denied' ? 'Skipped' : '')}</b>
          </div>
        ))}
      </div>
    );
  }
  return (
    <div className="chat-question pending">
      {questions.map(q => (
        <div key={q.question} className="chat-question-one">
          {q.header && <span className="chat-question-header">{q.header}</span>}
          <div className="chat-question-text">{q.question}</div>
          <div className="chat-question-options" role={q.multiSelect ? 'group' : 'radiogroup'}>
            {(q.options ?? []).map(o => {
              const on = (picked[q.question] ?? []).includes(o.label);
              return (
                <button key={o.label} role={q.multiSelect ? 'checkbox' : 'radio'} aria-checked={on} className={`chat-question-option${on ? ' on' : ''}`}
                  onClick={() => choose(q, o.label)}>
                  <Codicon name={q.multiSelect ? (on ? 'pass-filled' : 'circle-large') : (on ? 'circle-large-filled' : 'circle-large')} />
                  <span><span className="chat-question-label">{o.label}</span>{o.description && <span className="muted"> {o.description}</span>}</span>
                </button>
              );
            })}
          </div>
          <input className="input chat-question-other" placeholder={q.multiSelect ? 'Something else, too…' : 'Or answer in your own words…'}
            value={other[q.question] ?? ''} onChange={e => {
              const v = e.target.value;
              setOther(o => ({ ...o, [q.question]: v }));
              if (v && !q.multiSelect) { setPicked(p => ({ ...p, [q.question]: [] })); }
            }}
            onKeyDown={e => { if (e.key === 'Enter' && complete) { submit(); } }} />
        </div>
      ))}
      <div className="chat-permission-buttons">
        <button className="button" disabled={!complete} onClick={submit}>Answer</button>
        <button className="button secondary" onClick={() => answerPermission(item.id, 'deny', { message: 'The user skipped the question; go on with your best judgment.' })}>Skip</button>
      </div>
    </div>
  );
}

/** ExitPlanMode: the plan Claude made in plan mode, to approve (and how to go on) or to keep planning. */
function PlanCard({ item }: { item: Extract<ChatItem, { kind: 'permission' }> }) {
  const plan = String((item.input as { plan?: unknown })?.plan ?? '');
  const [feedback, setFeedback] = useState('');
  const approve = (mode: 'default' | 'acceptEdits') => {
    // Out of plan mode for this chat and the next ones, as Claude Code leaves plan mode on approval.
    void updateSetting('chat.claude.permissionMode', mode === 'acceptEdits' ? 'acceptEdits' : 'ask');
    answerPermission(item.id, 'allow', { mode });
  };
  return (
    <div className={`chat-plan ${item.status}`}>
      <div className="chat-plan-title"><Codicon name="checklist" /> {item.status === 'pending' ? 'Claude\'s plan' : item.status === 'allowed' ? 'Plan approved' : 'Kept planning'}</div>
      <div className="chat-plan-body"><Markdown text={plan} /></div>
      {item.status === 'pending' && (
        <>
          <div className="chat-permission-buttons">
            <button className="button" title="Leave plan mode; Claude asks before edits and commands" onClick={() => approve('default')}>Approve</button>
            <button className="button secondary" title="Leave plan mode and accept Claude's edits without asking" onClick={() => approve('acceptEdits')}>Approve, Accept Edits</button>
          </div>
          <div className="chat-plan-feedback">
            <input className="input" placeholder="Or say what to change, and keep planning…" value={feedback} onChange={e => setFeedback(e.target.value)}
              onKeyDown={e => { if (e.key === 'Enter') { answerPermission(item.id, 'deny', { message: feedback }); } }} />
            <button className="button secondary" onClick={() => answerPermission(item.id, 'deny', { message: feedback })}>Keep Planning</button>
          </div>
        </>
      )}
    </div>
  );
}

function PermissionCard({ item }: { item: Extract<ChatItem, { kind: 'permission' }> }) {
  if (item.toolName === 'AskUserQuestion') { return <QuestionCard item={item} />; }
  if (item.toolName === 'ExitPlanMode') { return <PlanCard item={item} />; }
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

/** The message without what Studio adds for Claude (where the user is looking). */
function shownText(text: string): string {
  return text.replace(/\n*\[The user is looking at [^\]]*\]\s*$/, '');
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
      <div className={`chat-user-bubble${item.queued ? ' queued' : ''}`}>
        {item.queued && (
          <div className="chat-queued"><Codicon name="list-ordered" /> Queued: sent when Claude finishes
            <button className="link-button" onClick={() => unqueue(item.id)}>Cancel</button>
          </div>
        )}
        {shownText(item.text)}
        {item.images && item.images.length > 0 && <ChatImages srcs={item.images.map(imageUrl)} className="in-bubble" />}
      </div>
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
