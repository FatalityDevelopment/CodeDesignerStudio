import { test } from 'node:test';
import assert from 'node:assert/strict';
import { hooksIn, validateHook, withHook, withoutHook } from './hooks.ts';

const settings = {
  model: 'opus',
  hooks: {
    PreToolUse: [{ matcher: 'Bash', hooks: [{ type: 'command', command: 'check.ps1', timeout: 10 }] }],
    Stop: [{ hooks: [{ type: 'command', command: 'notify.ps1' }] }],
  },
};

test('hooks are read from a settings object, flattened with their place', () => {
  assert.deepEqual(hooksIn(settings, 'user', 'p').map(h => [h.event, h.matcher, h.command, h.timeout, h.group, h.index]), [
    ['PreToolUse', 'Bash', 'check.ps1', 10, 0, 0],
    ['Stop', '', 'notify.ps1', undefined, 0, 0],
  ]);
});

test('adding joins the group with the same matcher, and keeps every other setting', () => {
  const a = withHook(settings, 'PreToolUse', 'Bash', 'log.ps1');
  assert.equal(a.model, 'opus');
  assert.equal(a.hooks.PreToolUse.length, 1);
  assert.deepEqual(a.hooks.PreToolUse[0].hooks.map((h: any) => h.command), ['check.ps1', 'log.ps1']);
  const b = withHook({}, 'PostToolUse', 'Edit|Write', 'format.ps1', 30);
  assert.deepEqual(b, { hooks: { PostToolUse: [{ matcher: 'Edit|Write', hooks: [{ type: 'command', command: 'format.ps1', timeout: 30 }] }] } });
  assert.equal(settings.hooks.PreToolUse[0].hooks.length, 1, 'the original is not changed');
});

test('removing tidies up empty groups, events and the hooks key', () => {
  const a = withoutHook(settings, 'Stop', 0, 0);
  assert.equal(a.hooks.Stop, undefined);
  const b = withoutHook(a, 'PreToolUse', 0, 0);
  assert.deepEqual(b, { model: 'opus' });
  assert.throws(() => withoutHook(settings, 'Stop', 3, 0), /no longer there/);
});

test('new hooks are checked', () => {
  assert.equal(validateHook('PreToolUse', 'x', 10), null);
  assert.match(validateHook('OnSave', 'x', undefined)!, /Unknown event/);
  assert.match(validateHook('Stop', ' ', undefined)!, /command/);
  assert.match(validateHook('Stop', 'x', -1)!, /timeout/);
});
