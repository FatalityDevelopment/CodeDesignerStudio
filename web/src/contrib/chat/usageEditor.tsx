// Token Usage: where a chat's tokens go. What fills the context window (system prompt, built-in tools, each MCP
// server's tools loaded or deferred, memory files, skills, the conversation), what each turn read and wrote, which
// tools' results were largest, the session's cost per model, and the plan's rate limits.

import { Fragment, useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import { registerEditorType, registerStatusItem } from '../../platform/contributions';
import { getSetting } from '../../platform/configuration';
import * as editors from '../../workbench/editorService';
import { openFile } from '../files/files';
import { activeChatId, chatOptions, chatState, items } from './chatService';
import { chatTotals, contextFill, fillLevel, formatTokens, usageReport, type ContextUsage, type UsageReport } from './usage';

const USAGE_EDITOR = 'chat.usage';

let inFlight: Promise<void> | null = null;

/** Asks Claude Code what fills the open chat's context and what the session used. */
export function refreshUsage(): Promise<void> {
  inFlight ??= (async () => {
    const chatId = activeChatId();
    const turns = chatTotals(items()).turns.length;
    try {
      const res = await fetch(`/api/chat/usage?${new URLSearchParams({ id: chatId })}`, { method: 'POST', body: JSON.stringify({ options: chatOptions() }) });
      const body = await res.json();
      if (!res.ok) { throw new Error(body.error ?? 'Claude Code did not answer.'); }
      usageReport.set({ ...(body as Omit<UsageReport, 'chatId' | 'turns'>), chatId, turns });
    } finally { inFlight = null; }
  })();
  return inFlight;
}

export function openUsage(): void {
  editors.openEditor({ typeId: USAGE_EDITOR, resource: 'chat-usage', title: 'Token Usage', icon: 'dashboard' });
}

function pct(part: number, whole: number): string {
  return whole ? `${Math.round((part / whole) * 100)}%` : '';
}

function Meter({ value, max, level }: { value: number; max: number; level?: string }) {
  return <div className={`usage-meter ${level ?? ''}`}><div style={{ width: `${Math.min(100, max ? (value / max) * 100 : 0)}%` }} /></div>;
}

const CATEGORY_COLORS: Record<string, string> = {
  'System prompt': '#c586c0', 'System tools': '#808080', 'MCP tools': '#4ec9b0', 'MCP server instructions': '#4ec9b0',
  'Memory files': '#d97757', Skills: '#dcdcaa', 'Custom agents': '#9cdcfe', Messages: '#569cd6', 'Autocompact buffer': '#3a3d41',
};

function ContextSection({ context }: { context: ContextUsage }) {
  const used = context.categories.filter(c => c.kind !== 'deferred' && c.kind !== 'free');
  const deferred = context.categories.filter(c => c.kind === 'deferred');
  const max = context.maxTokens || 1;
  return (
    <section className="account-card">
      <header><Codicon name="layers" /><h2>Context window</h2>
        <span className="muted">{formatTokens(context.totalTokens)} of {formatTokens(context.maxTokens)} ({context.percentage}%){context.model ? ` · ${context.model}` : ''}</span></header>
      <div className="usage-stack" role="img" aria-label="Context window by category">
        {used.map(c => <div key={c.name} title={`${c.name}: ${formatTokens(c.tokens)}`} style={{ width: `${(c.tokens / max) * 100}%`, background: CATEGORY_COLORS[c.name] ?? '#569cd6' }} />)}
      </div>
      <table className="usage-table">
        <tbody>
          {used.map(c => (
            <tr key={c.name}>
              <td><span className="usage-swatch" style={{ background: CATEGORY_COLORS[c.name] ?? '#569cd6' }} />{c.name}</td>
              <td className="num">{formatTokens(c.tokens)}</td><td className="num muted">{pct(c.tokens, max)}</td>
            </tr>
          ))}
          {deferred.map(c => (
            <tr key={c.name} className="muted" title="Listed by name only; a tool's definition enters the context when Claude loads it">
              <td><span className="usage-swatch deferred" />{c.name}</td><td className="num">{formatTokens(c.tokens)}</td><td className="num">not loaded</td>
            </tr>
          ))}
        </tbody>
      </table>
      {context.autoCompactThreshold && (
        <p className="muted">Claude Code summarizes the conversation (auto-compact) at {formatTokens(context.autoCompactThreshold)} tokens.</p>
      )}
      {context.messages && (context.messages.toolResults + context.messages.toolCalls + context.messages.assistant + context.messages.user) > 0 && (
        <p className="muted">
          Conversation: your messages {formatTokens(context.messages.user)}, Claude's {formatTokens(context.messages.assistant)},
          tool calls {formatTokens(context.messages.toolCalls)}, tool results {formatTokens(context.messages.toolResults)}
          {context.messages.attachments ? `, attachments ${formatTokens(context.messages.attachments)}` : ''}.
        </p>
      )}
    </section>
  );
}

function McpSection({ context }: { context: ContextUsage }) {
  const [open, setOpen] = useState<string | null>(null);
  if (!context.mcpServers.length) { return null; }
  return (
    <section className="account-card">
      <header><Codicon name="plug" /><h2>MCP tool definitions</h2><span className="muted">loaded ones are in every request</span></header>
      <table className="usage-table">
        <thead><tr><th>Server</th><th className="num">Tools</th><th className="num">Loaded</th><th className="num">Deferred</th></tr></thead>
        <tbody>
          {context.mcpServers.map(s => (
            <Fragment key={s.name}>
              <tr className="usage-row-button" onClick={() => setOpen(open === s.name ? null : s.name)}>
                <td><Codicon name={open === s.name ? 'chevron-down' : 'chevron-right'} /> {s.name}</td>
                <td className="num">{s.tools.length}</td>
                <td className="num">{s.loadedTokens ? formatTokens(s.loadedTokens) : '—'}</td>
                <td className="num muted">{s.tokens - s.loadedTokens ? formatTokens(s.tokens - s.loadedTokens) : '—'}</td>
              </tr>
              {open === s.name && s.tools.map(t => (
                <tr key={`${s.name}:${t.name}`} className="usage-subrow">
                  <td><code>{t.name}</code></td><td />
                  <td className="num">{t.loaded ? formatTokens(t.tokens) : ''}</td>
                  <td className="num muted">{t.loaded ? '' : formatTokens(t.tokens)}</td>
                </tr>
              ))}
            </Fragment>
          ))}
        </tbody>
      </table>
    </section>
  );
}

function ChatSection() {
  const totals = chatTotals(items());
  const showCost = getSetting<string>('chat.claude.account') === 'apiKey';
  if (!totals.turns.length) { return null; }
  return (
    <section className="account-card">
      <header><Codicon name="comment-discussion" /><h2>This chat</h2>
        <span className="muted">{totals.turns.length} turn{totals.turns.length === 1 ? '' : 's'} · {formatTokens(totals.input)} in · {formatTokens(totals.output)} out
          {totals.input ? ` · ${pct(totals.cacheRead, totals.input)} from cache` : ''}</span></header>
      <table className="usage-table">
        <thead><tr><th>Turn</th><th className="num">Input</th><th className="num">Cache read</th><th className="num">Cache write</th><th className="num">Output</th><th className="num">Context after</th>{showCost && <th className="num">Cost</th>}</tr></thead>
        <tbody>
          {totals.turns.map((t, i) => (
            <tr key={t.id}>
              <td>{i + 1}<span className="muted">{t.durationMs ? ` · ${(t.durationMs / 1000).toFixed(1)}s` : ''}</span></td>
              <td className="num">{formatTokens(t.inputTokens ?? 0)}</td>
              <td className="num muted">{formatTokens(t.cacheReadTokens ?? 0)}</td>
              <td className="num muted">{formatTokens(t.cacheWriteTokens ?? 0)}</td>
              <td className="num">{formatTokens(t.outputTokens ?? 0)}</td>
              <td className="num">{t.contextTokens !== undefined ? formatTokens(t.contextTokens) : ''}</td>
              {showCost && <td className="num">{t.costUsd !== undefined ? `$${t.costUsd.toFixed(4)}` : ''}</td>}
            </tr>
          ))}
        </tbody>
      </table>
      <p className="muted">Input counts everything sent with each request, cache included; cache reads cost about a tenth of uncached input.</p>
    </section>
  );
}

function ToolResultsSection() {
  const tools = chatTotals(items()).tools;
  if (!tools.length) { return null; }
  const total = tools.reduce((a, t) => a + t.tokens, 0);
  return (
    <section className="account-card">
      <header><Codicon name="tools" /><h2>Tool results in this chat</h2><span className="muted">≈ {formatTokens(total)} tokens (estimated)</span></header>
      <table className="usage-table">
        <thead><tr><th>Tool</th><th className="num">Calls</th><th className="num">Tokens</th><th className="num">Largest</th><th /></tr></thead>
        <tbody>
          {tools.slice(0, 30).map(t => (
            <tr key={`${t.server}:${t.name}`}>
              <td>{t.server && <span className="muted">{t.server}: </span>}<code>{t.name}</code></td>
              <td className="num">{t.calls}</td><td className="num">{formatTokens(t.tokens)}</td><td className="num muted">{formatTokens(t.largest)}</td>
              <td className="usage-bar-cell"><Meter value={t.tokens} max={tools[0].tokens} /></td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="muted">Each result stays in the context, and is read again by every later request, until the conversation is compacted.</p>
    </section>
  );
}

function SessionSection({ report }: { report: UsageReport }) {
  const u = report.usage;
  const subscription = getSetting<string>('chat.claude.account') !== 'apiKey';
  return (
    <>
      {u.rateLimits.length > 0 && (
        <section className="account-card">
          <header><Codicon name="pulse" /><h2>Plan limits</h2>{u.subscription && <span className="muted">Claude {u.subscription}</span>}</header>
          {u.rateLimits.map(l => (
            <div key={l.label} className="usage-limit">
              <div className="usage-limit-label"><span>{l.label}</span><span className="muted">{Math.round(l.percent)}%{l.resetsAt ? ` · resets ${new Date(l.resetsAt).toLocaleString()}` : ''}</span></div>
              <Meter value={l.percent} max={100} level={l.severity} />
            </div>
          ))}
        </section>
      )}
      {u.models.length > 0 && (
        <section className="account-card">
          <header><Codicon name="sparkle" /><h2>Session</h2>
            <span className="muted">since Claude Code started for this chat{u.costUsd ? ` · $${u.costUsd.toFixed(4)}${subscription ? ' at API prices (your plan covers it)' : ''}` : ''}</span></header>
          <table className="usage-table">
            <thead><tr><th>Model</th><th className="num">Input</th><th className="num">Cache read</th><th className="num">Cache write</th><th className="num">Output</th><th className="num">Cost</th></tr></thead>
            <tbody>
              {u.models.map(m => (
                <tr key={m.model}>
                  <td><code>{m.model}</code></td><td className="num">{formatTokens(m.inputTokens)}</td><td className="num muted">{formatTokens(m.cacheReadTokens)}</td>
                  <td className="num muted">{formatTokens(m.cacheWriteTokens)}</td><td className="num">{formatTokens(m.outputTokens)}</td><td className="num">${m.costUsd.toFixed(4)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {(u.linesAdded > 0 || u.linesRemoved > 0) && <p className="muted">Lines changed: +{u.linesAdded} −{u.linesRemoved}.</p>}
        </section>
      )}
    </>
  );
}

function ExtrasSection({ context }: { context: ContextUsage }) {
  if (!context.memoryFiles.length && !context.skills.length) { return null; }
  return (
    <section className="account-card">
      <header><Codicon name="book" /><h2>Instructions and skills</h2></header>
      <table className="usage-table">
        <tbody>
          {context.memoryFiles.map(f => (
            <tr key={f.path} className="usage-row-button" onClick={() => openFile(f.path, { pinned: true })}><td><Codicon name="file" /> {f.path}</td><td className="num">{formatTokens(f.tokens)}</td></tr>
          ))}
          {context.skills.slice(0, 15).map(s => <tr key={s.name}><td><Codicon name="lightbulb" /> {s.name} <span className="muted">(description)</span></td><td className="num">{formatTokens(s.tokens)}</td></tr>)}
        </tbody>
      </table>
    </section>
  );
}

function UsageEditor() {
  const report = usageReport();
  const chatId = activeChatId();
  const turns = chatTotals(items()).turns.length;
  const busy = !!chatState()?.busy;
  const [loading, setLoading] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const load = () => {
    setLoading(true);
    setProblem(null);
    refreshUsage().catch(err => setProblem(err instanceof Error ? err.message : String(err))).finally(() => setLoading(false));
  };
  const stale = !report || report.chatId !== chatId || report.turns !== turns;
  // Ask when opened, and again after each turn while open.
  useEffect(() => { if (stale && !busy) { load(); } }, [chatId, turns, busy]);
  const current = report?.chatId === chatId ? report : null;
  return (
    <div className="accounts">
      <div className="accounts-inner wide">
        <div className="mcp-title">
          <h1>Token Usage</h1>
          <span className="muted">{chatState()?.title ?? 'New Chat'}</span>
          <button className="button secondary" disabled={loading} onClick={load}><Codicon name={loading ? 'loading' : 'refresh'} className={loading ? 'codicon-modifier-spin' : ''} /> Refresh</button>
        </div>
        <p className="accounts-intro">What fills the context window is sent with every request, so trimming it (fewer loaded MCP tools, shorter
          instructions, smaller tool results) lowers the cost of every turn.</p>
        {problem && <div className="chat-notice error"><Codicon name="error" /><span>{problem}</span></div>}
        {current && <ContextSection context={current.context} />}
        {current && <McpSection context={current.context} />}
        <ChatSection />
        <ToolResultsSection />
        {current && <SessionSection report={current} />}
        {current && <ExtrasSection context={current.context} />}
        {!current && !problem && <div className="editor-loading" />}
      </div>
    </div>
  );
}

/** The context meter, for the chat header and the status bar. */
export function contextSummary(): { text: string; tooltip: string; level: 'normal' | 'warning' | 'critical'; tokens: number; max: number | null } | null {
  const fill = contextFill(chatTotals(items()), usageReport(), activeChatId());
  if (!fill) { return null; }
  const level = fillLevel(fill.tokens, fill.max);
  const text = fill.max ? `${formatTokens(fill.tokens)} / ${formatTokens(fill.max)}` : formatTokens(fill.tokens);
  return { text, tooltip: `Context: ${fill.tokens.toLocaleString()} tokens${fill.max ? ` of ${fill.max.toLocaleString()} (${pct(fill.tokens, fill.max)})` : ''}\nClick for Token Usage`, level, ...fill };
}

export function ContextMeter() {
  const s = contextSummary();
  if (!s) { return null; }
  return (
    <button className={`chat-header-context ${s.level}`} title={s.tooltip} onClick={openUsage}>
      <Codicon name="dashboard" /> {s.text}
      {s.max && <Meter value={s.tokens} max={s.max} level={s.level} />}
    </button>
  );
}

export function activateUsage(): void {
  registerEditorType({ typeId: USAGE_EDITOR, render: () => <UsageEditor /> });
  registerCommand({ id: 'workbench.action.chat.usage', title: 'Token Usage', category: 'Chat', run: openUsage });
  registerStatusItem({
    id: 'chat.context', alignment: 'right', priority: 50, command: 'workbench.action.chat.usage',
    icon: () => 'dashboard', text: () => contextSummary()?.text ?? '', tooltip: () => contextSummary()?.tooltip ?? 'Token Usage',
    visible: () => !!contextSummary(),
  });
}
