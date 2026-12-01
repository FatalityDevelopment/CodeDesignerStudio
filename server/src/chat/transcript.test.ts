import { test } from 'node:test';
import assert from 'node:assert/strict';
import { MAX_RESULT_CHARS, Transcript } from './transcript.ts';

const stream = (event: object, parent: string | null = null) => ({ type: 'stream_event', event, parent_tool_use_id: parent });

test('init gives the session id and model', () => {
  const t = new Transcript();
  t.ingest({ type: 'system', subtype: 'init', session_id: 'abc', model: 'claude-opus-5-5' });
  assert.equal(t.sessionId, 'abc');
  assert.equal(t.model, 'claude-opus-5-5');
});

test('streamed text grows one item, and the final assistant message does not repeat it', () => {
  const t = new Transcript();
  t.ingest(stream({ type: 'message_start', message: { id: 'm1' } }));
  t.ingest(stream({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }));
  t.ingest(stream({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'Hello' } }));
  t.ingest(stream({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: ', world' } }));
  t.ingest({ type: 'assistant', message: { id: 'm1', content: [{ type: 'text', text: 'Hello, world' }] } });
  assert.deepEqual(t.items, [{ kind: 'text', id: 'm1:0', text: 'Hello, world', parent: null }]);
});

test('text arrives whole when it was not streamed', () => {
  const t = new Transcript();
  t.ingest({ type: 'assistant', message: { id: 'm2', content: [{ type: 'text', text: 'All at once' }] } });
  assert.equal(t.items.length, 1);
  assert.equal((t.items[0] as { text: string }).text, 'All at once');
});

test('a tool call shows while running, gets its input, then its result', () => {
  const t = new Transcript();
  t.ingest(stream({ type: 'message_start', message: { id: 'm3' } }));
  t.ingest(stream({ type: 'content_block_start', index: 1, content_block: { type: 'tool_use', id: 'tu1', name: 'Bash' } }));
  assert.deepEqual(t.get('tu1'), { kind: 'tool', id: 'tu1', name: 'Bash', input: {}, status: 'running', parent: null });
  t.ingest({ type: 'assistant', message: { id: 'm3', content: [{ type: 'tool_use', id: 'tu1', name: 'Bash', input: { command: 'ls' } }] } });
  t.ingest({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'tu1', content: [{ type: 'text', text: 'a.txt' }] }] } });
  assert.deepEqual(t.get('tu1'), { kind: 'tool', id: 'tu1', name: 'Bash', input: { command: 'ls' }, status: 'done', result: 'a.txt', parent: null, resultTokens: 2 });
});

test('failed tools are errors, and long results are cut', () => {
  const t = new Transcript();
  t.ingest({ type: 'assistant', message: { id: 'm4', content: [{ type: 'tool_use', id: 'tu2', name: 'Read', input: {} }] } });
  t.ingest({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'tu2', is_error: true, content: 'x'.repeat(MAX_RESULT_CHARS + 50) }] } });
  const tool = t.get('tu2') as { status: string; result: string };
  assert.equal(tool.status, 'error');
  assert.ok(tool.result.endsWith('(50 more characters)'));
});

test('the end of a turn closes running tools and pending approvals and records the cost', () => {
  const t = new Transcript();
  t.ingest({ type: 'assistant', message: { id: 'm5', content: [{ type: 'tool_use', id: 'tu3', name: 'Bash', input: {} }] } });
  t.upsert({ kind: 'permission', id: 'p1', toolName: 'Bash', input: {}, status: 'pending' });
  t.ingest({ type: 'result', subtype: 'success', is_error: false, total_cost_usd: 0.0123, duration_ms: 4200, num_turns: 2, session_id: 'abc' });
  assert.equal((t.get('tu3') as { status: string }).status, 'error');
  assert.equal((t.get('p1') as { status: string }).status, 'denied');
  const result = t.items.at(-1) as { kind: string; costUsd: number; durationMs: number };
  assert.equal(result.kind, 'result');
  assert.equal(result.costUsd, 0.0123);
  assert.equal(t.sessionId, 'abc');
});

test('subagent text keeps its parent tool', () => {
  const t = new Transcript();
  t.ingest(stream({ type: 'message_start', message: { id: 'sub1' } }, 'task1'));
  t.ingest(stream({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: 'working' } }, 'task1'));
  assert.deepEqual(t.items[0], { kind: 'text', id: 'sub1:0', text: 'working', parent: 'task1' });
});

test('a saved transcript loads back', () => {
  const t = new Transcript([{ kind: 'user', id: 'u1', text: 'hi' }]);
  assert.equal(t.get('u1')?.kind, 'user');
});

test('user hooks show while running and with their output; the app\'s own callback hooks do not', () => {
  const t = new Transcript();
  t.ingest({ type: 'system', subtype: 'hook_started', hook_id: 'h1', hook_name: 'check.ps1', hook_event: 'PreToolUse' });
  assert.deepEqual(t.get('hook:h1'), { kind: 'hook', id: 'hook:h1', event: 'PreToolUse', name: 'check.ps1', status: 'running' });
  t.ingest({ type: 'system', subtype: 'hook_response', hook_id: 'h1', hook_name: 'check.ps1', hook_event: 'PreToolUse', exit_code: 2, stderr: 'blocked: rm -rf' });
  assert.deepEqual(t.get('hook:h1'), { kind: 'hook', id: 'hook:h1', event: 'PreToolUse', name: 'check.ps1', status: 'error', output: 'blocked: rm -rf' });
  t.ingest({ type: 'system', subtype: 'hook_started', hook_id: 'h2', hook_name: 'cds-snapshot', hook_event: 'PreToolUse' });
  assert.equal(t.get('hook:h2'), undefined);
});

test('the turn result counts input (cache included) and output tokens', () => {
  const t = new Transcript();
  t.ingest({ type: 'result', is_error: false, usage: { input_tokens: 10, cache_read_input_tokens: 1000, output_tokens: 50 } });
  const r = t.items.at(-1) as { inputTokens: number; outputTokens: number };
  assert.equal(r.inputTokens, 1010);
  assert.equal(r.outputTokens, 50);
});

test('init lists the chat\'s tools', () => {
  const t = new Transcript();
  t.ingest({ type: 'system', subtype: 'init', tools: ['Bash', 'Edit', 'mcp__filmcraft__render'] });
  assert.deepEqual(t.tools, ['Bash', 'Edit', 'mcp__filmcraft__render']);
});

test('the turn result splits input into uncached, cache read and cache write, with the context size and window', () => {
  const t = new Transcript();
  t.ingest({ type: 'assistant', message: { id: 'a1', usage: { input_tokens: 5, cache_read_input_tokens: 9000, cache_creation_input_tokens: 1000, output_tokens: 200 }, content: [] } });
  // A subagent's requests do not fill the main context.
  t.ingest({ type: 'assistant', parent_tool_use_id: 'task', message: { id: 's1', usage: { input_tokens: 50000, output_tokens: 1 }, content: [] } });
  t.ingest({
    type: 'result', is_error: false,
    usage: { input_tokens: 15, cache_read_input_tokens: 18000, cache_creation_input_tokens: 1000, output_tokens: 300 },
    modelUsage: {
      'claude-opus-5-5': { inputTokens: 15, cacheReadInputTokens: 18000, cacheCreationInputTokens: 1000, outputTokens: 300, costUSD: 0.05, contextWindow: 200000 },
      'claude-haiku-5-5': { inputTokens: 50000, outputTokens: 1, costUSD: 0.01, contextWindow: 200000 },
    },
  });
  const r = t.items.at(-1) as Record<string, unknown>;
  assert.equal(r.uncachedTokens, 15);
  assert.equal(r.cacheReadTokens, 18000);
  assert.equal(r.cacheWriteTokens, 1000);
  assert.equal(r.contextTokens, 10205);
  assert.equal(r.contextWindow, 200000);
  assert.deepEqual(r.models, [
    { model: 'claude-opus-5-5', inputTokens: 19015, outputTokens: 300, costUsd: 0.05 },
    { model: 'claude-haiku-5-5', inputTokens: 50000, outputTokens: 1, costUsd: 0.01 },
  ]);
});

test('a tool result counts the tokens of all of it, even when cut for the panel', () => {
  const t = new Transcript();
  t.ingest({ type: 'assistant', message: { id: 'm9', content: [{ type: 'tool_use', id: 'big', name: 'mcp__ps2__dump', input: {} }] } });
  t.ingest({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'big', content: 'x'.repeat(MAX_RESULT_CHARS * 2) }] } });
  assert.equal((t.get('big') as { resultTokens: number }).resultTokens, MAX_RESULT_CHARS / 2);
});

test('a hook run shows its matcher, and what it printed once (as Claude Code sends it: output and stdout)', () => {
  const t = new Transcript();
  t.ingest({
    type: 'system', subtype: 'hook_response', hook_id: 'h9', hook_name: 'PostToolUse:Edit', hook_event: 'PostToolUse',
    output: 'hook-ran\n', stdout: 'hook-ran\n', stderr: '', exit_code: 0, outcome: 'success',
  });
  assert.deepEqual(t.get('hook:h9'), { kind: 'hook', id: 'hook:h9', event: 'PostToolUse', name: 'Edit', status: 'done', output: 'hook-ran\n' });
});

test('images in a tool result are kept by the store and named on the tool', () => {
  const kept: string[] = [];
  const t = new Transcript([], (type, data) => { kept.push(`${type}:${data}`); return `${kept.length}.png`; });
  t.ingest({ type: 'assistant', message: { id: 'm', content: [{ type: 'tool_use', id: 'shot', name: 'mcp__ps2__screenshot', input: {} }] } });
  const [tool] = t.ingest({
    type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'shot', content: [
      { type: 'text', text: '640x448' }, { type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'iVBORw0' } },
    ] }] },
  });
  assert.equal(tool.kind, 'tool');
  assert.deepEqual(tool.kind === 'tool' && tool.images, ['1.png']);
  assert.deepEqual(kept, ['image/png:iVBORw0']);
  assert.match(tool.kind === 'tool' ? tool.result ?? '' : '', /640x448/);
  // Without a store, the text stays and no image is named.
  const plain = new Transcript();
  plain.ingest({ type: 'assistant', message: { id: 'm', content: [{ type: 'tool_use', id: 'r', name: 'Read', input: {} }] } });
  const [read] = plain.ingest({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'r', content: [{ type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'x' } }] }] } });
  assert.equal(read.kind === 'tool' && read.images, undefined);
});
