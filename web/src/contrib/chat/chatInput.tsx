// The chat input, as VS Code's: attached context as chips over the text (the current file, files, the selection,
// pasted images), Add Context, `/` for skills and commands, and under it the model, effort, agent, mode and tools
// pickers with Send / Stop.

import { accountChoices } from '../accounts/claudeAccounts';
import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Codicon } from '../../base/Codicon';
import { getSetting, updateSetting } from '../../platform/configuration';
import { showContextMenu } from '../../platform/contextMenu';
import { fs } from '../../platform/fileSystem';
import { error as showError } from '../../platform/notifications';
import { activeCode } from '../files/files';
import {
  attach, attachments, chatState, composeMessage, connected, detach, interrupt, sendMessage, uploadImage, type Attachment,
} from './chatService';
import { attachSelection, draft, pickFileToAttach, selectionAttachment } from './chatContext';
import { capabilities, modelChoices, skillCommands } from './claudeInfo';
import { groupTools } from './toolDisplay';

const MODES: Array<[string, string]> = [['ask', 'Ask before acting'], ['acceptEdits', 'Accept edits'], ['auto', 'Auto'], ['plan', 'Plan only']];

/** Claude Code's built-in tools, listed before a chat has started and reported its own. */
const BUILT_IN_TOOLS = ['Bash', 'Edit', 'Write', 'Read', 'Glob', 'Grep', 'NotebookEdit', 'WebFetch', 'WebSearch', 'Task', 'TodoWrite'];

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

/** Which tools Claude may use in new chats (chat.disabledTools lists the ones it may not). */
function ToolsPicker() {
  // Where the popover sits: drawn over the whole window (side bars clip their contents), above the button.
  const [at, setAt] = useState<{ left: number; bottom: number } | null>(null);
  const open = at !== null;
  const box = useRef<HTMLDivElement>(null);
  const popover = useRef<HTMLDivElement>(null);
  const disabled = getSetting<string[]>('chat.disabledTools') ?? [];
  const known = chatState()?.tools?.length ? chatState()!.tools! : BUILT_IN_TOOLS;
  const all = [...new Set([...known, ...disabled])];
  const groups = groupTools(all);

  useEffect(() => {
    if (!open) { return; }
    const outside = (e: PointerEvent) => {
      const target = e.target as Node;
      if (!box.current?.contains(target) && !popover.current?.contains(target)) { setAt(null); }
    };
    const escape = (e: KeyboardEvent) => { if (e.key === 'Escape') { setAt(null); } };
    const close = () => setAt(null);
    window.addEventListener('pointerdown', outside);
    window.addEventListener('keydown', escape);
    window.addEventListener('resize', close);
    return () => {
      window.removeEventListener('pointerdown', outside);
      window.removeEventListener('keydown', escape);
      window.removeEventListener('resize', close);
    };
  }, [open]);

  const toggle = () => {
    if (open) { setAt(null); return; }
    const r = box.current!.getBoundingClientRect();
    const width = Math.min(280, window.innerWidth - 16);
    setAt({ left: Math.max(8, Math.min(r.left, window.innerWidth - width - 8)), bottom: window.innerHeight - r.top + 6 });
  };

  /**
   * A click flips the tools from what the setting holds now (not what this render or the checkbox saw: clicks can
   * come faster than renders): all on turns them off, anything off turns them all on.
   */
  const flip = (names: string[]) => {
    const next = new Set(getSetting<string[]>('chat.disabledTools') ?? []);
    const allOn = names.every(n => !next.has(n));
    for (const n of names) { if (allOn) { next.add(n); } else { next.delete(n); } }
    void updateSetting('chat.disabledTools', [...next].sort());
  };

  return (
    <div className="chat-tools-picker" ref={box}>
      <button className={`action${disabled.length ? ' chat-tools-limited' : ''}`} onClick={toggle} aria-expanded={open}
        title={disabled.length ? `Tools (${disabled.length} turned off)` : 'Tools'}>
        <Codicon name="tools" />{disabled.length > 0 && <span className="chat-tools-count">{all.length - disabled.length}</span>}
      </button>
      {at && createPortal(
        <div className="chat-tools-popover" role="dialog" aria-label="Tools" ref={popover}
          style={{ left: at.left, bottom: at.bottom, maxHeight: Math.min(360, Math.max(160, window.innerHeight - at.bottom - 16)) }}>
          <div className="chat-tools-title">Tools Claude may use <span className="muted">· applies from the next message</span></div>
          {groups.map(g => {
            const offCount = g.tools.filter(t => disabled.includes(t.name)).length;
            return (
              <div key={g.group} className="chat-tools-group">
                <label className="chat-tools-group-label">
                  <input type="checkbox" checked={offCount === 0} ref={el => { if (el) { el.indeterminate = offCount > 0 && offCount < g.tools.length; } }}
                    onChange={() => flip(g.tools.map(t => t.name))} />
                  <Codicon name={g.group === 'Built-in' ? 'tools' : 'plug'} /> {g.group}
                </label>
                {g.tools.map(t => (
                  <label key={t.name} className="chat-tools-item" title={t.name}>
                    <input type="checkbox" checked={!disabled.includes(t.name)} onChange={() => flip([t.name])} />
                    {t.label}
                  </label>
                ))}
              </div>
            );
          })}
        </div>,
        document.body,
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

const CHIP_ICONS: Record<Attachment['kind'], string> = { file: 'file', selection: 'selection', image: 'file-media' };

function Chip({ icon, label, title, off, onClick, onRemove }: {
  icon: string; label: string; title: string; off?: boolean; onClick?: () => void; onRemove?: () => void;
}) {
  return (
    <span className={`chat-chip${off ? ' off' : ''}`} title={title}>
      <button className="chat-chip-main" onClick={onClick} disabled={!onClick}><Codicon name={icon} /><span>{label}</span></button>
      {onRemove && <button className="chat-chip-remove" title="Remove" onClick={onRemove}><Codicon name="close" /></button>}
    </span>
  );
}

export function ChatInput({ onSent }: { onSent: () => void }) {
  const busy = !!chatState()?.busy;
  const [text, setText] = useState('');
  const [withFile, setWithFile] = useState(true);
  const input = useRef<HTMLTextAreaElement>(null);
  const code = activeCode();
  const attached = attachments();
  const pending = draft();

  // Actions elsewhere (Ask Claude about Selection…) put text here.
  useEffect(() => {
    if (pending === null) { return; }
    setText(pending);
    draft.set(null);
    input.current?.focus();
  }, [pending]);

  // The current file goes along as VS Code's implicit context unless it is already attached or turned off.
  const implicit = code && withFile && !attached.some(a => a.path === code.file.resource) ? code.file.resource : null;

  /** Sends now, or (while Claude works) queues the message for when the turn ends, as Claude Code does. */
  const send = () => {
    const message = text.trim();
    if (!message) { return; }
    let full = composeMessage(message, attached);
    // The current file is a hint (where the user is looking), not something Claude must read.
    if (implicit) {
      const sel = selectionAttachment();
      full += `\n\n[The user is looking at ${implicit}${sel?.lines ? ` (lines ${sel.lines[0]}-${sel.lines[1]} selected)` : ''}.]`;
    }
    const images = attached.filter(a => a.kind === 'image').map(a => a.path);
    if (sendMessage(full, images)) { setText(''); attachments.set([]); onSent(); }
  };

  const addImages = (files: File[], how: string) => {
    for (const blob of files) {
      void uploadImage(blob)
        .then(path => attach({ kind: 'image', path, label: blob.name && how === 'Dropped' ? blob.name : `${how} image ${new Date().toLocaleTimeString()}` }))
        .catch(err => showError(err instanceof Error ? err.message : String(err)));
    }
  };

  const onPaste = (e: React.ClipboardEvent) => {
    const images = [...e.clipboardData.items].filter(i => i.kind === 'file' && i.type.startsWith('image/')).map(i => i.getAsFile()).filter((f): f is File => !!f);
    if (!images.length) { return; }
    e.preventDefault();
    addImages(images, 'Pasted');
  };

  const [dropping, setDropping] = useState(false);
  const onDrop = (e: React.DragEvent) => {
    e.preventDefault();
    setDropping(false);
    const files = [...e.dataTransfer.files];
    const images = files.filter(f => f.type.startsWith('image/'));
    addImages(images, 'Dropped');
    if (images.length < files.length) { showError('Only images can be dropped here; attach files with Add Context.'); }
  };

  const addContext = (e: React.MouseEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    showContextMenu({ clientX: r.left, clientY: r.top - 4, preventDefault() {} }, [
      { label: 'Files…', run: pickFileToAttach },
      { label: 'Selection', run: attachSelection, disabled: !selectionAttachment() },
      { label: 'Current File', run: () => { if (code) { attach({ kind: 'file', path: code.file.resource, label: code.input.title }); } }, disabled: !code },
    ]);
  };

  return (
    <div className="chat-input-area">
      <SlashSuggestions text={text} onPick={name => { setText(`/${name} `); input.current?.focus(); }} />
      <div className={`chat-input-box${dropping ? ' dropping' : ''}`}
        onDragOver={e => { if (e.dataTransfer.types.includes('Files')) { e.preventDefault(); setDropping(true); } }}
        onDragLeave={e => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) { setDropping(false); } }}
        onDrop={onDrop}>
        <div className="chat-chips">
          <button className="chat-chip chat-add-context" title="Add Context (files, selection; paste images into the text)" onClick={addContext}>
            <Codicon name="attach" /><span>Add Context…</span>
          </button>
          {code && !attached.some(a => a.path === code.file.resource) && (
            <Chip icon={withFile ? 'eye' : 'eye-closed'} label={code.input.title} off={!withFile} onClick={() => setWithFile(!withFile)}
              title={withFile ? 'The current file goes with your message. Click to leave it out.' : 'Click to send the current file with your message.'} />
          )}
          {attached.map(a => (a.kind === 'image' ? (
            <span key={`image:${a.path}`} className="chat-chip chat-image-chip" title={a.label}>
              <img src={fs.url(a.path)} alt={a.label} />
              <button className="action" title="Remove" onClick={() => detach(a)}><Codicon name="close" /></button>
            </span>
          ) : (
            <Chip key={`${a.kind}:${a.path}:${a.lines?.join('-') ?? ''}`} icon={CHIP_ICONS[a.kind]} label={a.label}
              title={a.kind === 'selection' ? `${a.path}, lines ${a.lines?.join('-')}` : a.path} onRemove={() => detach(a)} />
          )))}
        </div>
        <textarea ref={input} className="chat-input" rows={Math.min(8, Math.max(2, text.split('\n').length))} value={text}
          placeholder={!connected() ? 'Connecting to the Code Designer server…'
            : busy ? 'Claude is working: a message now waits until it finishes (Esc stops it)'
              : 'Ask Claude… (Enter to send, Shift+Enter for a new line, / for commands; paste or drop images)'}
          disabled={!connected()} spellCheck={false}
          onChange={e => setText(e.target.value)} onPaste={onPaste}
          onKeyDown={e => {
            if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); }
            else if (e.key === 'Escape' && busy) { e.preventDefault(); interrupt(); }
          }} />
        <div className="chat-input-toolbar">
          <ModelPicker />
          <EffortPicker />
          <AgentPicker />
          <Picker setting="chat.claude.permissionMode" options={MODES} title="What Claude may do without asking" />
          <Picker setting="chat.claude.account" options={accountChoices()} title="Account: which Claude subscription (or the API key) the chat runs on" />
          <ToolsPicker />
          <span className="chat-input-spacer" />
          {busy && <button className="action chat-send" title="Stop (Esc)" onClick={interrupt}><Codicon name="debug-stop" /></button>}
          {(!busy || text.trim()) && (
            <button className="action chat-send" title={busy ? 'Queue: sent when Claude finishes (Enter)' : 'Send (Enter)'} disabled={!text.trim()} onClick={send}>
              <Codicon name={busy ? 'list-ordered' : 'send'} />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
