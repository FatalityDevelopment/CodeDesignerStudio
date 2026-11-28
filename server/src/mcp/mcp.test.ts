import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { addJson, redact, validateNew, type McpServerConfig } from './config.ts';
import { checkMcpServer } from './health.ts';

const stdio = (over: Partial<McpServerConfig> = {}): McpServerConfig =>
  ({ name: 'demo', scope: 'user', type: 'stdio', command: 'demo.exe', args: [], env: {}, ...over });

test('new servers are checked before Claude Code sees them', () => {
  assert.equal(validateNew(stdio()), null);
  assert.match(validateNew(stdio({ name: 'bad name' }))!, /name/);
  assert.match(validateNew(stdio({ command: ' ' }))!, /command/);
  assert.equal(validateNew({ name: 'web', scope: 'project', type: 'http', url: 'https://example.test/mcp' }), null);
  assert.match(validateNew({ name: 'web', scope: 'project', type: 'http', url: 'file:///x' })!, /http/);
  assert.match(validateNew(stdio({ scope: 'global' as never }))!, /scope/);
});

test('add-json gets the server without name or scope, and the page never sees secrets', () => {
  assert.deepEqual(JSON.parse(addJson(stdio({ args: ['mcp'], env: { KEY: 'secret' } }))), { type: 'stdio', command: 'demo.exe', args: ['mcp'], env: { KEY: 'secret' } });
  assert.deepEqual(redact(stdio({ env: { KEY: 'secret' } })).env, { KEY: '••••' });
  assert.deepEqual(redact({ name: 'w', scope: 'user', type: 'http', url: 'https://x.test', headers: { Authorization: 'Bearer t' } }).headers, { Authorization: '••••' });
});

// A minimal MCP server: answers initialize and tools/list over stdio.
const FAKE = `
let buf = '';
process.stdin.on('data', d => {
  buf += d;
  let nl;
  while ((nl = buf.indexOf('\\n')) >= 0) {
    const m = JSON.parse(buf.slice(0, nl)); buf = buf.slice(nl + 1);
    if (m.method === 'initialize') process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: m.id, result: { protocolVersion: m.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'fake', version: '1.2.3' } } }) + '\\n');
    if (m.method === 'tools/list') process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: m.id, result: { tools: [{ name: 'read_memory', description: 'Reads memory' }] } }) + '\\n');
  }
});
`;

test('a working stdio server reports connected with its tools; a broken one fails with why', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'cds-mcp-'));
  try {
    const script = join(dir, 'fake.cjs');
    await writeFile(script, FAKE);
    const ok = await checkMcpServer(stdio({ command: process.execPath, args: [script] }));
    assert.equal(ok.status, 'connected');
    assert.equal(ok.serverName, 'fake');
    assert.equal(ok.serverVersion, '1.2.3');
    assert.deepEqual(ok.tools, [{ name: 'read_memory', description: 'Reads memory' }]);

    const crash = join(dir, 'crash.cjs');
    await writeFile(crash, "console.error('boom: missing config'); process.exit(3);");
    const bad = await checkMcpServer(stdio({ command: process.execPath, args: [crash] }));
    assert.equal(bad.status, 'failed');
    assert.match(bad.error!, /code 3.*boom/);

    const missing = await checkMcpServer(stdio({ command: join(dir, 'nope.exe') }));
    assert.equal(missing.status, 'failed');
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
