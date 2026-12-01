import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { HttpError, listFiles, readRange, writeRange, requirePath, sortEntries, statusFor, type Entry } from './files.ts';

test('paths must be given and absolute', () => {
  assert.throws(() => requirePath(null), HttpError);
  assert.throws(() => requirePath('relative/file.txt'), /absolute/);
  assert.equal(requirePath(join(tmpdir(), 'a', '..', 'b')), join(tmpdir(), 'b'));
});

test('errors map to HTTP statuses', () => {
  const err = (code: string) => Object.assign(new Error(code), { code });
  assert.equal(statusFor(err('ENOENT')), 404);
  assert.equal(statusFor(err('EEXIST')), 409);
  assert.equal(statusFor(err('EPERM')), 403);
  assert.equal(statusFor(err('EISDIR')), 400);
  assert.equal(statusFor(new HttpError(413, 'big')), 413);
  assert.equal(statusFor(new Error('?')), 500);
});

test('entries sort folders first, then names naturally', () => {
  const e = (name: string, type: Entry['type']): Entry => ({ name, path: name, type, size: 0, mtime: 0 });
  const sorted = sortEntries([e('file10.txt', 'file'), e('b', 'directory'), e('File2.txt', 'file'), e('A', 'directory')]);
  assert.deepEqual(sorted.map(x => x.name), ['A', 'b', 'File2.txt', 'file10.txt']);
});

test('listFiles walks the tree, skips excluded folders and stops at the limit', async () => {
  const root = await mkdtemp(join(tmpdir(), 'cds-files-'));
  try {
    await mkdir(join(root, 'src', 'deep'), { recursive: true });
    await mkdir(join(root, 'node_modules', 'x'), { recursive: true });
    await writeFile(join(root, 'README.md'), '');
    await writeFile(join(root, 'src', 'a.ts'), '');
    await writeFile(join(root, 'src', 'deep', 'b.ts'), '');
    await writeFile(join(root, 'node_modules', 'x', 'index.js'), '');
    const all = await listFiles(root, ['node_modules']);
    assert.deepEqual(all.files.sort(), ['README.md', 'src/a.ts', 'src/deep/b.ts']);
    assert.equal(all.truncated, false);
    const two = await listFiles(root, ['node_modules'], 2);
    assert.equal(two.files.length, 2);
    assert.equal(two.truncated, true);
  } finally {
    await rm(root, { recursive: true });
  }
});

test('readRange reads a stretch of a file, shorter at its end', async () => {
  const root = await mkdtemp(join(tmpdir(), 'cds-range-'));
  try {
    const file = join(root, 'disk.raw');
    await writeFile(file, Buffer.from([0, 1, 2, 3, 4, 5, 6, 7]));
    assert.deepEqual([...await readRange(file, 2, 3)], [2, 3, 4]);
    assert.deepEqual([...await readRange(file, 6, 10)], [6, 7]);
    assert.equal((await readRange(file, 100, 4)).length, 0);
    await assert.rejects(readRange(file, -1, 4), HttpError);
    await assert.rejects(readRange(file, 0, 65 * 1024 * 1024), /64 MiB/);
    await writeRange(file, 2, new Uint8Array([9, 9]));
    assert.deepEqual([...await readRange(file, 0, 8)], [0, 1, 9, 9, 4, 5, 6, 7]);
    await assert.rejects(writeRange(join(root, 'missing.raw'), 0, new Uint8Array(1)));
  } finally {
    await rm(root, { recursive: true });
  }
});
