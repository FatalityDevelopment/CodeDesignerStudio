import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseContextUsage, parseUsage } from './usage.ts';

test('context usage groups MCP tools by server, loaded and deferred, biggest first', () => {
  const c = parseContextUsage({
    model: 'claude-opus-5-5', totalTokens: 40739, maxTokens: 1000000, percentage: 4, autoCompactThreshold: 967000, isAutoCompactEnabled: true,
    categories: [{ name: 'System prompt', tokens: 2153, kind: 'used' }, { name: 'MCP tools (deferred)', tokens: 900, isDeferred: true }],
    mcpTools: [
      { name: 'mcp__ps2__read_memory', serverName: 'ps2', tokens: 300, isLoaded: true },
      { name: 'mcp__ps2__disassemble', serverName: 'ps2', tokens: 500, isLoaded: false },
      { name: 'mcp__film__render', serverName: 'film', tokens: 100, isLoaded: false },
    ],
    gridRows: [[{}]],
    skills: { skillFrontmatter: [{ name: 'a', tokens: 5 }, { name: 'b', tokens: 9 }] },
  });
  assert.equal(c.percentage, 4);
  assert.deepEqual(c.categories[1], { name: 'MCP tools (deferred)', tokens: 900, kind: 'deferred' });
  assert.deepEqual(c.mcpServers, [
    { name: 'ps2', tokens: 800, loadedTokens: 300, tools: [{ name: 'disassemble', tokens: 500, loaded: false }, { name: 'read_memory', tokens: 300, loaded: true }] },
    { name: 'film', tokens: 100, loadedTokens: 0, tools: [{ name: 'render', tokens: 100, loaded: false }] },
  ]);
  assert.deepEqual(c.skills.map(s => s.name), ['b', 'a']);
  assert.equal(c.messages, null);
  assert.ok(!('gridRows' in c));
});

test('session usage keeps per-model tokens and the plan rate limits', () => {
  const u = parseUsage({
    session: {
      total_cost_usd: 1.25, total_api_duration_ms: 5000, total_lines_added: 10, total_lines_removed: 2,
      model_usage: { 'claude-opus-5-5': { inputTokens: 10, cacheReadInputTokens: 900, cacheCreationInputTokens: 90, outputTokens: 50, costUSD: 1.25 } },
    },
    subscription_type: 'max',
    rate_limits: { limits: [{ kind: 'weekly_all', group: 'weekly', percent: 42, resets_at: '2026-12-01T00:00:00Z', severity: 'normal', is_active: true }] },
  });
  assert.deepEqual(u.models, [{ model: 'claude-opus-5-5', inputTokens: 10, cacheReadTokens: 900, cacheWriteTokens: 90, outputTokens: 50, costUsd: 1.25 }]);
  assert.deepEqual(u.rateLimits, [{ label: 'weekly all', percent: 42, resetsAt: '2026-12-01T00:00:00Z', severity: 'normal', active: true }]);
  assert.equal(u.subscription, 'max');
  // Signed out or on an API key: no plan limits.
  assert.deepEqual(parseUsage({ session: {}, rate_limits: null }).rateLimits, []);
  assert.deepEqual(parseUsage({ rate_limits: { five_hour: { utilization: 80, resets_at: null } } }).rateLimits,
    [{ label: 'five hour', percent: 80, resetsAt: null, severity: 'warning', active: false }]);
});
