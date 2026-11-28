import { describe, expect, it } from 'vitest';
import type { ChatItem } from './chatService';
import { chatTotals, contextFill, fillLevel, formatTokens, type UsageReport } from './usage';

const turn = (id: string, extra: object): ChatItem => ({ kind: 'result', id, isError: false, ...extra });

describe('token usage', () => {
  it('formats counts compactly', () => {
    expect(formatTokens(950)).toBe('950');
    expect(formatTokens(1234)).toBe('1.2k');
    expect(formatTokens(12_345)).toBe('12k');
    expect(formatTokens(1_000_000)).toBe('1M');
    expect(formatTokens(1_250_000)).toBe('1.25M');
  });

  it('adds up turns and ranks tool results by tokens', () => {
    const items: ChatItem[] = [
      { kind: 'tool', id: 't1', name: 'mcp__ps2__dump_memory', input: {}, status: 'done', parent: null, resultTokens: 8000 },
      { kind: 'tool', id: 't2', name: 'Read', input: {}, status: 'done', parent: null, resultTokens: 500 },
      { kind: 'tool', id: 't3', name: 'mcp__ps2__dump_memory', input: {}, status: 'done', parent: null, resultTokens: 2000 },
      turn('r1', { inputTokens: 1000, cacheReadTokens: 800, outputTokens: 50, contextTokens: 1050, contextWindow: 200_000 }),
      turn('r2', { inputTokens: 3000, cacheReadTokens: 2500, outputTokens: 70, contextTokens: 3070 }),
      { kind: 'result', id: 'bad', isError: true, text: 'auth failed' },
    ];
    const t = chatTotals(items);
    expect(t.turns.length).toBe(2);
    expect([t.input, t.cacheRead, t.output]).toEqual([4000, 3300, 120]);
    expect(t.context).toBe(3070);
    expect(t.contextWindow).toBe(200_000);
    expect(t.tools).toEqual([
      { name: 'dump_memory', server: 'ps2', calls: 2, tokens: 10_000, largest: 8000 },
      { name: 'Read', server: null, calls: 1, tokens: 500, largest: 500 },
    ]);
  });

  it('uses the context report only while it is about the chat as it is', () => {
    const totals = chatTotals([turn('r1', { inputTokens: 10, outputTokens: 1, contextTokens: 5000 })]);
    const report = { chatId: 'a', turns: 1, context: { totalTokens: 40_000, maxTokens: 1_000_000 } } as UsageReport;
    expect(contextFill(totals, report, 'a')).toEqual({ tokens: 40_000, max: 1_000_000 });
    // A newer turn: the turn's own count, with the window the report gave.
    expect(contextFill(totals, { ...report, turns: 0 }, 'a')).toEqual({ tokens: 5000, max: 1_000_000 });
    expect(contextFill(totals, report, 'other')).toEqual({ tokens: 5000, max: null });
    expect(contextFill(chatTotals([]), null, 'a')).toBeNull();
  });

  it('warns from 75% and is critical from 90%', () => {
    expect(fillLevel(70, 100)).toBe('normal');
    expect(fillLevel(75, 100)).toBe('warning');
    expect(fillLevel(95, 100)).toBe('critical');
    expect(fillLevel(95, null)).toBe('normal');
  });
});
