import { test } from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import type { WebSocket } from 'ws';
import { handle, TOOLS } from './studio.ts';
import { attachWorkbench, callWorkbench } from '../shell/openRequests.ts';

test('the studio MCP server introduces itself and lists its UI tools', async () => {
  const init = await handle({ id: 1, method: 'initialize', params: { protocolVersion: '2025-03-26' } }) as any;
  assert.equal(init.result.protocolVersion, '2025-03-26');
  assert.equal(init.result.serverInfo.name, 'studio');
  assert.ok(init.result.capabilities.tools);
  assert.equal(await handle({ method: 'notifications/initialized' }), undefined);
  const list = await handle({ id: 2, method: 'tools/list' }) as any;
  const names = list.result.tools.map((t: { name: string }) => t.name);
  for (const name of ['ui_state', 'ui_snapshot', 'ui_click', 'ui_type', 'ui_key', 'ui_run_command', 'ui_open', 'device_list', 'device_storage', 'device_expansion']) { assert.ok(names.includes(name), name); }
  // What is on a console's save media is its own MCP server's (ps2 mcp: ps2_card_list...).
  assert.ok(!names.some((n: string) => n.startsWith('media_')), 'no media tools');
  for (const t of TOOLS) { assert.doesNotMatch(t.description, /memcard|hard disk bay|network adapter/i, t.name); }
  for (const t of TOOLS) { assert.equal(t.inputSchema.type, 'object', t.name); }
  const unknown = await handle({ id: 3, method: 'tools/call', params: { name: 'rm_rf' } }) as any;
  assert.equal(unknown.error.code, -32602);
  assert.equal((await handle({ id: 4, method: 'resources/list' }) as any).error.code, -32601);
});

/** A workbench tab's socket that answers UI calls with `answer`. */
function fakeTab(answer: (m: { id: number; tool: string; args: unknown }) => unknown) {
  const socket = Object.assign(new EventEmitter(), {
    OPEN: 1, readyState: 1,
    send(text: string) {
      const m = JSON.parse(text);
      if (m.type !== 'ui') { return; }
      const reply = answer(m);
      if (reply !== undefined) { setImmediate(() => socket.emit('message', JSON.stringify({ type: 'ui-result', id: m.id, ...reply as object }))); }
    },
  });
  return socket as unknown as WebSocket & EventEmitter;
}

test('UI calls run in the tab focused last and come back', async () => {
  const older = fakeTab(() => ({ result: 'older' }));
  const newer = fakeTab(m => (m.tool === 'ui_fail' ? { error: 'nope' } : { result: { tool: m.tool, args: m.args } }));
  attachWorkbench(older);
  attachWorkbench(newer);
  const later = () => new Promise(r => setTimeout(r, 5));
  await later();
  newer.emit('message', JSON.stringify({ type: 'focus' }));
  assert.deepEqual(await callWorkbench('ui_state', { a: 1 }), { tool: 'ui_state', args: { a: 1 } });
  await assert.rejects(callWorkbench('ui_fail', {}), /nope/);
  const silent = fakeTab(() => undefined);
  attachWorkbench(silent);
  await later();
  silent.emit('message', JSON.stringify({ type: 'focus' }));
  await assert.rejects(callWorkbench('ui_state', {}, 50), /did not answer/);
  for (const s of [older, newer, silent]) { s.emit('close'); }
  await assert.rejects(callWorkbench('ui_state', {}), /No Code Designer Studio window/);
});

test('the studio server is known once set, for the MCP Servers page', async () => {
  const { setStudioServer, studioMcpServer } = await import('../chat/session.ts');
  setStudioServer(null);
  assert.equal(studioMcpServer(), null);
  setStudioServer({ command: 'node', args: ['studio.ts', '--port', '5181'] });
  assert.deepEqual(studioMcpServer(), { command: 'node', args: ['studio.ts', '--port', '5181'] });
  setStudioServer(null);
});
