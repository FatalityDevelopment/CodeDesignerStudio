import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { EditTracker, editedPath } from './edits.ts';

test('only file-editing tools have an edited path; relative paths are the folder\'s', () => {
  assert.equal(editedPath('Read', { file_path: '/a' }, null), null);
  assert.equal(editedPath('Edit', { file_path: join(tmpdir(), 'x.ts') }, null), join(tmpdir(), 'x.ts'));
  assert.equal(editedPath('Write', { file_path: 'src/a.ts' }, tmpdir()), join(tmpdir(), 'src', 'a.ts'));
  assert.equal(editedPath('Edit', {}, null), null);
});

test('a file is saved once per turn, then undone, kept, or restored across turns', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'cds-edits-'));
  try {
    const a = join(dir, 'a.txt');
    const created = join(dir, 'new.txt');
    await writeFile(a, 'v1');
    const t = new EditTracker();

    t.startTurn('u1');
    assert.equal(await t.snapshot(a), true);
    assert.equal(await t.snapshot(a), false);
    await writeFile(a, 'v2');
    assert.equal(t.applied(a), true);
    assert.equal(t.applied(a), false);
    assert.equal(await t.snapshot(created), true);
    await writeFile(created, 'made');
    t.applied(created);
    assert.deepEqual(t.summary(0), [{ path: a, status: 'changed', created: false }, { path: created, status: 'changed', created: true }]);

    t.startTurn('u2');
    await t.snapshot(a);
    await writeFile(a, 'v3');
    t.applied(a);

    // Undo in the latest turn goes back to that turn's start.
    await t.undo(1, a);
    assert.equal(await readFile(a, 'utf8'), 'v2');
    t.keep(0, created);
    assert.equal(t.find(0, created)?.status, 'kept');

    // Restoring to before the first message puts everything back, created files removed.
    await writeFile(a, 'v4');
    assert.deepEqual((await t.restoreTo('u1')).sort(), [a, created].sort());
    assert.equal(await readFile(a, 'utf8'), 'v1');
    assert.equal(existsSync(created), false);
    assert.deepEqual(await t.restoreTo('missing'), []);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('a denied edit (snapshotted before the approval) is not listed, undone or restored', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'cds-edits-'));
  try {
    const a = join(dir, 'a.txt');
    await writeFile(a, 'v1');
    const t = new EditTracker();
    t.startTurn('u1');
    await t.snapshot(a);
    // Denied: the file never changes, and the user edits it by hand afterwards.
    await writeFile(a, 'by hand');
    assert.deepEqual(t.summary(0), []);
    await t.undo(0, a);
    assert.deepEqual(await t.restoreTo('u1'), []);
    assert.equal(await readFile(a, 'utf8'), 'by hand');
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
