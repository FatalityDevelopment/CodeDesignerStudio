import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isPlausibleAnthropicKey, maskKey } from './accounts.ts';
import { claudeArgs, DEFAULT_OPTIONS, isChatId, parseOptions, permissionKey } from './session.ts';

test('Claude Code runs in stream-json mode with approvals over its control channel', () => {
  const args = claudeArgs(DEFAULT_OPTIONS, null);
  for (const flag of ['-p', '--verbose', '--include-partial-messages']) { assert.ok(args.includes(flag), flag); }
  assert.equal(args[args.indexOf('--input-format') + 1], 'stream-json');
  assert.equal(args[args.indexOf('--output-format') + 1], 'stream-json');
  assert.equal(args[args.indexOf('--permission-prompt-tool') + 1], 'stdio');
  // "Ask" is Claude Code's default: no mode flag, no model, no resume.
  for (const flag of ['--permission-mode', '--model', '--effort', '--resume', '--mcp-config']) { assert.ok(!args.includes(flag), flag); }
});

test('options become flags, and a saved chat resumes', () => {
  const args = claudeArgs({
    ...DEFAULT_OPTIONS, model: 'opus', effort: 'high', permissionMode: 'acceptEdits',
    mcpServers: { ps2emulator: { command: 'C:\\ps2.exe', args: ['mcp', '--attach', '127.0.0.1:28100'] } },
  }, 'session-1');
  assert.equal(args[args.indexOf('--model') + 1], 'opus');
  assert.equal(args[args.indexOf('--effort') + 1], 'high');
  assert.equal(args[args.indexOf('--permission-mode') + 1], 'acceptEdits');
  assert.equal(args[args.indexOf('--resume') + 1], 'session-1');
  assert.deepEqual(JSON.parse(args[args.indexOf('--mcp-config') + 1]), {
    mcpServers: { ps2emulator: { command: 'C:\\ps2.exe', args: ['mcp', '--attach', '127.0.0.1:28100'] } },
  });
});

test('options from the panel are checked', () => {
  const o = parseOptions({
    auth: 'apiKey', model: 'opus; rm -rf', effort: 'max', permissionMode: 'bypassPermissions',
    mcpServers: { 'bad name!': { command: 'x', args: [] }, ok: { command: 'y', args: ['a', 1] }, good: { command: 'z', args: ['mcp'] } },
  });
  assert.equal(o.auth, 'apiKey');
  assert.equal(o.model, 'default');
  assert.equal(o.effort, 'max');
  // Bypassing every approval is not something the panel can ask for.
  assert.equal(o.permissionMode, 'ask');
  assert.deepEqual(Object.keys(o.mcpServers), ['good']);
});

test('"always allow" covers a command exactly, other tools by name', () => {
  assert.equal(permissionKey('Bash', { command: 'npm test' }), 'Bash:npm test');
  assert.equal(permissionKey('Edit', { file_path: 'a.ts' }), 'Edit');
});

test('chat ids and API keys are checked; keys show masked', () => {
  assert.ok(isChatId('chat-1a2b3c4d'));
  assert.ok(!isChatId('../../etc'));
  assert.ok(isPlausibleAnthropicKey('sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123'));
  assert.ok(!isPlausibleAnthropicKey('sk-proj-something'));
  assert.equal(maskKey('sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123'), 'sk-ant-api…0123');
});

test('a chat names an added Claude account by its id, and nothing else', () => {
  assert.equal(parseOptions({ claudeAccount: '0a1b2c3d' }).claudeAccount, '0a1b2c3d');
  assert.equal(parseOptions({ claudeAccount: '../../etc' }).claudeAccount, null);
  assert.equal(parseOptions({}).claudeAccount, null);
});

test('the studio server joins every chat unless it is switched off', async () => {
  const { setStudioServer } = await import('./session.ts');
  setStudioServer({ command: 'node', args: ['studio.ts'] });
  try {
    assert.ok(parseOptions({}).mcpServers.studio);
    const off = parseOptions({ disallowedTools: ['mcp__studio', 'mcp__ps2emulator'] });
    assert.equal(off.mcpServers.studio, undefined);
    assert.deepEqual(off.disallowedTools, ['mcp__studio', 'mcp__ps2emulator']);
  } finally {
    setStudioServer(null);
  }
});
