import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { BUILTIN_PACKS, installPack, listPacks, packFile, uninstallPack, validateManifest } from './packs.ts';

const manifest = (id: string, extra: object = {}) => ({
  id, name: id.toUpperCase(), version: '1.0.0', console: { id, name: id, games: ['bin'] }, ...extra,
});

async function pack(dir: string, m: object, files: Record<string, string> = {}): Promise<string> {
  await mkdir(dir, { recursive: true });
  await writeFile(join(dir, 'console.json'), JSON.stringify(m));
  for (const [name, text] of Object.entries(files)) { await writeFile(join(dir, name), text); }
  return dir;
}

test('a manifest says what is wrong with it', () => {
  assert.deepEqual(validateManifest(manifest('ps2')), []);
  assert.match(validateManifest({ ...manifest('ps2'), id: 'PS 2' }).join(), /"id"/);
  assert.match(validateManifest({ ...manifest('ps2'), version: 'one' }).join(), /"version"/);
  assert.match(validateManifest({ ...manifest('ps2'), console: undefined }).join(), /"console"/);
  assert.match(validateManifest({ ...manifest('ps2'), emulators: [{ id: 'x', name: 'X', args: [1] }] }).join(), /args/);
  assert.match(validateManifest({ ...manifest('ps2'), main: '../escape.js' }).join(), /"main"/);
  assert.deepEqual(validateManifest([]), ['console.json is not a JSON object.']);
});

test('user packs replace shipped ones, and broken ones are listed with their problems', async () => {
  const root = await mkdtemp(join(tmpdir(), 'packs-'));
  try {
    await pack(join(root, 'builtin', 'ps2'), manifest('ps2'));
    await pack(join(root, 'builtin', 'n64'), manifest('n64'));
    await pack(join(root, 'user', 'ps2-custom'), { ...manifest('ps2'), version: '2.0.0' });
    await mkdir(join(root, 'user', 'broken'), { recursive: true });
    await writeFile(join(root, 'user', 'broken', 'console.json'), '{ nope');
    const list = await listPacks(join(root, 'builtin'), join(root, 'user'));
    assert.deepEqual(list.map(p => [p.id, p.location, !!p.overrides]), [['n64', 'builtin', false], ['broken', 'user', false], ['ps2', 'user', true]]);
    assert.match(list[1].problems[0], /not valid JSON/);
    assert.deepEqual(await listPacks(join(root, 'none'), join(root, 'none2')), []);
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('files are served only from inside the pack', async () => {
  const p = { id: 'ps2', location: 'builtin' as const, dir: join(tmpdir(), 'pk'), manifest: {}, problems: [] };
  assert.equal(packFile(p, 'main.js'), join(tmpdir(), 'pk', 'main.js'));
  assert.equal(packFile(p, 'art/pad.svg'), join(tmpdir(), 'pk', 'art', 'pad.svg'));
  assert.equal(packFile(p, '../secret.txt'), null);
  assert.equal(packFile(p, join(tmpdir(), 'other.txt')), null);
});

test('install copies a pack in, uninstall removes only user packs', async () => {
  const root = await mkdtemp(join(tmpdir(), 'packs-'));
  try {
    const from = await pack(join(root, 'source'), manifest('snes', { main: 'main.js' }), { 'main.js': 'export function activate() {}' });
    const user = join(root, 'user');
    const installed = await installPack(from, user);
    assert.equal(installed.dir, join(user, 'snes'));
    assert.equal(await readFile(join(user, 'snes', 'main.js'), 'utf8'), 'export function activate() {}');
    await assert.rejects(installPack(join(root, 'missing'), user));
    await mkdir(join(root, 'empty'));
    await assert.rejects(installPack(join(root, 'empty'), user), /not a console pack/);
    await uninstallPack('snes', user);
    assert.equal(existsSync(join(user, 'snes')), false);
    await assert.rejects(uninstallPack('snes', user), /not an installed pack/);
    await assert.rejects(uninstallPack('../x', user), /No pack/);
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('the shipped packs are all valid', async () => {
  const list = await listPacks(BUILTIN_PACKS, join(tmpdir(), 'no-user-packs'));
  assert.ok(list.length >= 3);
  for (const p of list) { assert.deepEqual(p.problems, [], p.id); }
  assert.deepEqual(['n64', 'ps2', 'snes'].filter(id => !list.some(p => p.id === id)), []);
});
