import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { BUILTIN_CATALOG, loadCatalogs, readCatalog, validateEmulator, type CatalogEmulator } from './catalog.ts';
import { latestRelease, pickAsset, type ReleaseAsset } from './github.ts';
import { compareVersions, detect, findFile, install, installedVersion, systemTar, uninstall, type Progress } from './installer.ts';

const entry = (id: string, extra: object = {}) => ({
  id, name: id, consoles: ['ps2'], program: 'emu.exe', source: { type: 'github', repo: 'me/emu' }, ...extra,
});

test('catalog entries say what is wrong with them', () => {
  assert.deepEqual(validateEmulator(entry('emu')), []);
  assert.match(validateEmulator(entry('emu', { program: 'bin/emu.exe' })).join(), /"program"/);
  assert.match(validateEmulator(entry('emu', { source: { type: 'github', repo: 'nope' } })).join(), /owner\/name/);
  assert.match(validateEmulator(entry('emu', { source: { type: 'url', url: 'https://x/e.zip', version: '1' } })).join(), /sha256/);
  assert.match(validateEmulator(entry('emu', { source: { type: 'ftp' } })).join(), /"source"/);
});

test('later catalogs replace earlier entries, and broken ones are reported', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'catalog-'));
  try {
    await writeFile(join(dir, 'a.json'), JSON.stringify({ emulators: [entry('emu'), entry('other')] }));
    await writeFile(join(dir, 'b.json'), JSON.stringify({ emulators: [entry('emu', { name: 'Mine' }), entry('BAD')] }));
    const { emulators, problems } = await loadCatalogs([join(dir, 'a.json'), join(dir, 'b.json'), join(dir, 'missing.json')]);
    assert.deepEqual(emulators.map(e => [e.id, e.name]), [['emu', 'Mine'], ['other', 'other']]);
    assert.equal(problems.length, 2);
    assert.match((await readCatalog('https://example.invalid/c.json', (async () => new Response('', { status: 500 })) as typeof fetch)).problems[0], /HTTP 500/);
  } finally { await rm(dir, { recursive: true, force: true }); }
});

test('the shipped catalog is valid', async () => {
  const { emulators, problems } = await readCatalog(BUILTIN_CATALOG);
  assert.deepEqual(problems, []);
  assert.deepEqual(emulators.map(e => e.id), ['ps2emulator', 'px86', 'ndsemulator', 'px86-nds', 'xboxemulator']);
});

test('the Windows zip is picked from a release', () => {
  const a = (name: string): ReleaseAsset => ({ name, size: 1, url: name });
  assert.equal(pickAsset([a('src.tar.gz'), a('emu-linux-x64.zip'), a('emu-windows-x64.zip')])?.name, 'emu-windows-x64.zip');
  assert.equal(pickAsset([a('emu.zip')])?.name, 'emu.zip');
  assert.equal(pickAsset([a('one.zip'), a('two.zip')]), undefined);
  assert.equal(pickAsset([a('emu-windows-x64.zip'), a('emu-portable.zip')], '*portable*')?.name, 'emu-portable.zip');
});

test('versions compare as numbers', () => {
  assert.equal(compareVersions('v1.10.0', 'v1.9.2'), 1);
  assert.equal(compareVersions('1.2', '1.2.0'), 0);
  assert.equal(compareVersions('0.9.0', '1.0.0'), -1);
});

test('a missing release and an invisible private repository are told apart', async () => {
  const answers = (latest: number, repo: number) => (async (url: string) => new Response('{}', { status: String(url).endsWith('/latest') ? latest : repo })) as unknown as typeof fetch;
  assert.equal(await latestRelease('me/emu', { source: 'none' }, answers(404, 200)), null);
  await assert.rejects(latestRelease('me/emu', { source: 'none' }, answers(404, 404)), /sign in to GitHub/);
  await assert.rejects(latestRelease('me/emu', { source: 'gh', token: 'x' }, answers(404, 404)), /not visible/);
  await assert.rejects(latestRelease('me/emu', { source: 'gh', token: 'x' }, answers(401, 200)), /refused/);
});

async function zipOf(dir: string, files: Record<string, string>): Promise<Buffer> {
  const src = join(dir, 'src');
  for (const [name, text] of Object.entries(files)) {
    await mkdir(join(src, name, '..'), { recursive: true });
    await writeFile(join(src, name), text);
  }
  const zip = join(dir, 'emu.zip');
  execFileSync(systemTar(), ['-a', '-cf', zip, '-C', src, '.']);
  return readFile(zip);
}

test('install downloads, checks, unpacks and records; uninstall removes it', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'install-'));
  try {
    const zip = await zipOf(dir, { 'Emu/emu.exe': 'program', 'Emu/readme.txt': 'hi' });
    const sha = createHash('sha256').update(zip).digest('hex');
    const served = (async () => new Response(zip, { headers: { 'content-length': String(zip.length) } })) as unknown as typeof fetch;
    const e = entry('emu', { source: { type: 'url', url: 'https://example.invalid/emu-1.0.zip', version: '1.0.0', sha256: sha } }) as CatalogEmulator;
    const root = join(dir, 'emulators');
    const steps: Progress['type'][] = [];
    const installed = await install(e, p => steps.push(p.type), { root, fetcher: served });
    assert.equal(installed.version, '1.0.0');
    assert.equal(installed.verified, true);
    assert.equal(await readFile(installed.program, 'utf8'), 'program');
    assert.ok(installed.program.endsWith(join('1.0.0', 'Emu', 'emu.exe')));
    assert.deepEqual([...new Set(steps)], ['resolving', 'downloading', 'verifying', 'unpacking', 'done']);
    assert.deepEqual(await installedVersion('emu', root), installed);
    assert.deepEqual(await detect(['emu.exe'], [], 'emu', root), [installed.program]);

    // A download that is not the published file is never installed.
    const bad = entry('emu', { source: { type: 'url', url: 'https://example.invalid/emu-2.0.zip', version: '2.0.0', sha256: '0'.repeat(64) } }) as CatalogEmulator;
    await assert.rejects(install(bad, () => {}, { root, fetcher: served }), /not the published file/);
    assert.equal((await installedVersion('emu', root))?.version, '1.0.0');
    const wrongProgram = { ...e, program: 'other.exe' };
    await assert.rejects(install(wrongProgram, () => {}, { root, fetcher: served }), /has no other.exe/);

    await uninstall('emu', root);
    assert.equal(existsSync(join(root, 'emu')), false);
    await assert.rejects(uninstall('emu', root), /did not install/);
  } finally { await rm(dir, { recursive: true, force: true }); }
});

test('findFile looks a few folders down, and detect checks the usual places', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'find-'));
  try {
    await mkdir(join(dir, 'a', 'b'), { recursive: true });
    await writeFile(join(dir, 'a', 'b', 'PX86.exe'), '');
    assert.equal(await findFile(dir, 'px86.EXE'), join(dir, 'a', 'b', 'PX86.exe'));
    assert.equal(await findFile(dir, 'px86.exe', 1), null);
    process.env.STUDIO_TEST_DIR = dir;
    assert.deepEqual(await detect(['nothing.exe'], ['%STUDIO_TEST_DIR%\\a\\b\\PX86.exe', '%NOT_SET_ANYWHERE%\\x.exe'], undefined, join(dir, 'none')),
      [join(dir, 'a', 'b', 'PX86.exe')]);
  } finally { delete process.env.STUDIO_TEST_DIR; await rm(dir, { recursive: true, force: true }); }
});
