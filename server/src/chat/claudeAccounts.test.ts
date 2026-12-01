import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { mkdtemp, mkdir, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { shareDefaults, withConfigDir } from './claudeAccounts.ts';

test('an added account shares the default one\'s agents and skills and copies its settings', async () => {
  const root = await mkdtemp(join(tmpdir(), 'cds-claude-'));
  try {
    const from = join(root, 'default');
    await mkdir(join(from, 'agents'), { recursive: true });
    await writeFile(join(from, 'agents', 'helper.md'), 'agent');
    await writeFile(join(from, 'settings.json'), '{"model":"opus"}');
    await writeFile(join(from, '.credentials.json'), 'secret');
    const dir = join(root, 'second');
    await shareDefaults(dir, from);
    assert.equal(readFileSync(join(dir, 'agents', 'helper.md'), 'utf8'), 'agent', 'agents are shared');
    assert.equal(readFileSync(join(dir, 'settings.json'), 'utf8'), '{"model":"opus"}');
    assert.ok(!existsSync(join(dir, '.credentials.json')), 'the sign-in is not copied');
    assert.ok(!existsSync(join(dir, 'skills')), 'only what exists is shared');
    // Sharing again leaves what is there.
    await writeFile(join(dir, 'settings.json'), '{}');
    await shareDefaults(dir, from);
    assert.equal(readFileSync(join(dir, 'settings.json'), 'utf8'), '{}');
    assert.deepEqual((await readdir(dir)).sort(), ['agents', 'settings.json']);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test('Claude Code is pointed at an added account\'s folder, and left alone for the default', () => {
  assert.equal(withConfigDir({ A: '1' }, 'C:/x').CLAUDE_CONFIG_DIR, 'C:/x');
  assert.deepEqual(withConfigDir({ A: '1' }, undefined), { A: '1' });
});
