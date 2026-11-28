// Token usage for the panel: what each turn read and wrote (from the chat's items), what fills the context and
// what the session used (asked of Claude Code: /context and /usage), and where tool results put tokens.

import { signal } from '../../base/signals';
import type { ChatItem } from './chatService';

/** As server/src/chat/usage.ts defines them. */
export interface ContextUsage {
  model: string | null;
  totalTokens: number;
  maxTokens: number;
  percentage: number;
  autoCompactThreshold: number | null;
  categories: Array<{ name: string; tokens: number; kind: string }>;
  mcpServers: Array<{ name: string; tokens: number; loadedTokens: number; tools: Array<{ name: string; tokens: number; loaded: boolean }> }>;
  memoryFiles: Array<{ path: string; tokens: number }>;
  skills: Array<{ name: string; tokens: number }>;
  messages: { toolCalls: number; toolResults: number; assistant: number; user: number; attachments: number; byTool: Array<{ name: string; callTokens: number; resultTokens: number }> } | null;
}

export interface SessionUsage {
  costUsd: number;
  apiMs: number;
  linesAdded: number;
  linesRemoved: number;
  models: Array<{ model: string; inputTokens: number; cacheReadTokens: number; cacheWriteTokens: number; outputTokens: number; costUsd: number }>;
  subscription: string | null;
  rateLimits: Array<{ label: string; percent: number; resetsAt: string | null; severity: string; active: boolean }>;
}

export interface UsageReport {
  context: ContextUsage;
  usage: SessionUsage;
  chatId: string;
  /** How many turns the chat had when asked: a later turn makes the report stale. */
  turns: number;
}

/** The latest report for the open chat (null until asked). */
export const usageReport = signal<UsageReport | null>(null);

/** 1234 → 1.2k, 1234567 → 1.23M. */
export function formatTokens(n: number): string {
  if (n >= 1_000_000) { return `${(n / 1_000_000).toFixed(n >= 10_000_000 ? 1 : 2).replace(/\.?0+$/, '')}M`; }
  if (n >= 1000) { return `${(n / 1000).toFixed(n >= 10_000 ? 0 : 1).replace(/\.0$/, '')}k`; }
  return String(Math.round(n));
}

export type Turn = Extract<ChatItem, { kind: 'result' }>;

export interface ChatTotals {
  turns: Turn[];
  input: number;
  uncached: number;
  cacheRead: number;
  cacheWrite: number;
  output: number;
  /** The context after the latest turn, and how much it holds (when Claude Code said). */
  context: number | null;
  contextWindow: number | null;
  /** Tool results' tokens by tool (MCP tools as server: tool), biggest first. */
  tools: Array<{ name: string; server: string | null; calls: number; tokens: number; largest: number }>;
}

/** Adds up the chat's turns and tool results. */
export function chatTotals(items: readonly ChatItem[]): ChatTotals {
  const turns = items.filter((i): i is Turn => i.kind === 'result' && !i.isError && i.inputTokens !== undefined);
  const sum = (f: (t: Turn) => number | undefined) => turns.reduce((a, t) => a + (f(t) ?? 0), 0);
  const last = [...turns].reverse().find(t => t.contextTokens !== undefined);
  const byTool = new Map<string, ChatTotals['tools'][number]>();
  for (const item of items) {
    if (item.kind !== 'tool' || !item.resultTokens) { continue; }
    const mcp = /^mcp__(.+?)__(.+)$/.exec(item.name);
    const entry = byTool.get(item.name) ?? { name: mcp ? mcp[2] : item.name, server: mcp ? mcp[1] : null, calls: 0, tokens: 0, largest: 0 };
    entry.calls++;
    entry.tokens += item.resultTokens;
    entry.largest = Math.max(entry.largest, item.resultTokens);
    byTool.set(item.name, entry);
  }
  return {
    turns,
    input: sum(t => t.inputTokens), uncached: sum(t => t.uncachedTokens), cacheRead: sum(t => t.cacheReadTokens),
    cacheWrite: sum(t => t.cacheWriteTokens), output: sum(t => t.outputTokens),
    context: last?.contextTokens ?? null,
    contextWindow: [...turns].reverse().find(t => t.contextWindow)?.contextWindow ?? null,
    tools: [...byTool.values()].sort((a, b) => b.tokens - a.tokens),
  };
}

/** How full the context is: the report when it is about the chat as it is now, else the latest turn's numbers. */
export function contextFill(totals: ChatTotals, report: UsageReport | null, chatId: string): { tokens: number; max: number | null } | null {
  const current = report && report.chatId === chatId && report.turns === totals.turns.length ? report : null;
  if (current && current.context.totalTokens > 0) {
    return { tokens: current.context.totalTokens, max: current.context.maxTokens || totals.contextWindow };
  }
  const max = totals.contextWindow ?? (report?.chatId === chatId ? report.context.maxTokens || null : null);
  return totals.context === null ? null : { tokens: totals.context, max };
}

/** The meter's colour, as Claude Code's: warn from 75%, critical from 90%. */
export function fillLevel(tokens: number, max: number | null): 'normal' | 'warning' | 'critical' {
  if (!max) { return 'normal'; }
  const p = tokens / max;
  return p >= 0.9 ? 'critical' : p >= 0.75 ? 'warning' : 'normal';
}
