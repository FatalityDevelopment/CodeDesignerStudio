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
  assert.deepEqual(t.get('tu1'), { kind: 'tool', id: 'tu1', name: 'Bash', input: { command: 'ls' }, status: 'done', result: 'a.txt', parent: null });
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
