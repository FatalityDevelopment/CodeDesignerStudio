// Installing emulators: download (checking its SHA-256), unpack into a fresh folder of its own under
// <user data>/emulators/<id>/<version>, find the program, and record what is installed. Downloads are unpacked
// and never run here: the user starts the emulator from a workspace. Also finds emulators already on the machine.

import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createWriteStream, existsSync } from 'node:fs';
import { mkdir, mkdtemp, readdir, readFile, rename, rm, stat, writeFile } from 'node:fs/promises';
import { delimiter, join } from 'node:path';
import { Readable, Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { userDataDir } from '../files.ts';
import type { CatalogEmulator } from './catalog.ts';
import { downloadAsset, githubAuth, latestRelease, pickAsset } from './github.ts';

export interface Installed {
  id: string;
  version: string;
  /** The program to start. */
  program: string;
  dir: string;
  installedAt: string;
  file: string;
  sha256: string;
  /** Whether the download's SHA-256 was checked against a published one. */
  verified: boolean;
}

export type Progress =
  | { type: 'resolving' }
  | { type: 'downloading'; file: string; received: number; total: number }
  | { type: 'verifying' }
  | { type: 'unpacking' }
  | { type: 'done'; installed: Installed };

export function emulatorsDir(): string {
  return join(userDataDir(), 'emulators');
}

const SAFE = /^[a-z0-9][a-z0-9-]{0,39}$/;

export async function installedVersion(id: string, root = emulatorsDir()): Promise<Installed | null> {
  if (!SAFE.test(id)) { return null; }
  try {
    const i = JSON.parse(await readFile(join(root, id, 'installed.json'), 'utf8')) as Installed;
    return existsSync(i.program) ? i : null;
  } catch { return null; }
}

/** Versions compare as numbers where they are numbers ("v1.10.0" after "v1.9.2"). */
export function compareVersions(a: string, b: string): number {
  const parts = (v: string) => v.replace(/^v/i, '').split(/[.+-]/);
  const pa = parts(a); const pb = parts(b);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? '0'; const y = pb[i] ?? '0';
    const nx = Number(x); const ny = Number(y);
    const c = Number.isFinite(nx) && Number.isFinite(ny) ? nx - ny : x.localeCompare(y);
    if (c) { return Math.sign(c); }
  }
  return 0;
}

/** Finds a file by name in a folder, a few levels down (the program inside an unpacked download). */
export async function findFile(dir: string, name: string, depth = 4): Promise<string | null> {
  let entries;
  try { entries = await readdir(dir, { withFileTypes: true }); } catch { return null; }
  const hit = entries.find(e => e.isFile() && e.name.toLowerCase() === name.toLowerCase());
  if (hit) { return join(dir, hit.name); }
  if (depth <= 0) { return null; }
  for (const e of entries.filter(x => x.isDirectory()).sort((a, b) => a.name.localeCompare(b.name))) {
    const found = await findFile(join(dir, e.name), name, depth - 1);
    if (found) { return found; }
  }
  return null;
}

/**
 * Windows' own tar (bsdtar, Windows 10 and later): it reads zips and refuses paths leaving the folder. Named in
 * full, since a GNU tar earlier in PATH (Git's) cannot read zips and takes "C:" for a remote host.
 */
export function systemTar(): string {
  return process.platform === 'win32' ? join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe') : 'tar';
}

/** Unpacks a zip. */
function unzip(file: string, into: string): Promise<void> {
  return new Promise((done, fail) => {
    const [cmd, args] = process.platform === 'win32' || !existsSync('/usr/bin/unzip')
      ? [systemTar(), ['-xf', file, '-C', into]] : ['unzip', ['-q', file, '-d', into]];
    execFile(cmd, args, { timeout: 10 * 60_000, windowsHide: true }, err => (err ? fail(new Error(`Unpacking failed: ${err.message}`)) : done()));
  });
}

/** Where to download from, and the SHA-256 to expect. */
async function resolveDownload(e: CatalogEmulator, fetcher: typeof fetch) {
  const s = e.source;
  if (s.type === 'url') {
    return {
      version: s.version, file: decodeURIComponent(new URL(s.url).pathname.split('/').pop() || `${e.id}.zip`), expected: s.sha256.toLowerCase(),
      open: async () => {
        const res = await fetcher(s.url, { redirect: 'follow' });
        if (!res.ok || !res.body) { throw new Error(`Downloading ${s.url} failed (${res.status}).`); }
        return res;
      },
    };
  }
  const auth = await githubAuth();
  const release = await latestRelease(s.repo, auth, fetcher);
  if (!release) { throw new Error(`${s.repo} has no releases yet, so there is nothing to install. Use Existing… points Studio at a build you have.`); }
  const asset = pickAsset(release.assets, s.asset);
  if (!asset) { throw new Error(`${s.repo} ${release.tag} has no ${s.asset ?? 'Windows .zip'} download (it has ${release.assets.map(a => a.name).join(', ') || 'no files'}).`); }
  const digest = asset.digest?.startsWith('sha256:') ? asset.digest.slice(7).toLowerCase() : null;
  return { version: release.tag, file: asset.name, expected: digest, open: () => downloadAsset(asset, auth, fetcher) };
}

/** Downloads, checks and unpacks an emulator, replacing any installed version once the new one is in place. */
export async function install(e: CatalogEmulator, report: (p: Progress) => void, options: { root?: string; fetcher?: typeof fetch } = {}): Promise<Installed> {
  const root = options.root ?? emulatorsDir();
  const fetcher = options.fetcher ?? fetch;
  if (!SAFE.test(e.id)) { throw new Error(`Bad emulator id ${e.id}`); }
  if (!/\.zip$/i.test(e.source.type === 'url' ? e.source.url : (e.source.asset ?? '.zip'))) { throw new Error('Only .zip downloads can be installed.'); }
  report({ type: 'resolving' });
  const d = await resolveDownload(e, fetcher);
  if (!/\.zip$/i.test(d.file)) { throw new Error(`${d.file} is not a .zip; only zips can be installed.`); }

  const home = join(root, e.id);
  await mkdir(home, { recursive: true });
  // Everything happens in a fresh folder; only a finished install is moved into place.
  const work = await mkdtemp(join(home, '.download-'));
  try {
    const res = await d.open();
    const total = Number(res.headers.get('content-length')) || 0;
    const hash = createHash('sha256');
    let received = 0;
    let last = 0;
    const archive = join(work, 'download.zip');
    await pipeline(
      Readable.fromWeb(res.body as any),
      new Transform({
        transform(chunk: Buffer, _enc, next) {
          hash.update(chunk);
          received += chunk.length;
          if (received - last > 256 * 1024 || received === total) { last = received; report({ type: 'downloading', file: d.file, received, total }); }
          next(null, chunk);
        },
      }),
      createWriteStream(archive),
    );
    report({ type: 'verifying' });
    const sha256 = hash.digest('hex');
    if (d.expected && d.expected !== sha256) { throw new Error(`${d.file} is not the published file (SHA-256 ${sha256}, expected ${d.expected}); nothing was installed.`); }

    report({ type: 'unpacking' });
    const unpacked = join(work, 'files');
    await mkdir(unpacked);
    await unzip(archive, unpacked);
    const program = await findFile(unpacked, e.program);
    if (!program) { throw new Error(`${d.file} has no ${e.program} in it; nothing was installed.`); }

    const versionDir = join(home, d.version.replace(/[^\w.-]+/g, '_'));
    await rm(versionDir, { recursive: true, force: true });
    await rename(unpacked, versionDir);
    const installed: Installed = {
      id: e.id, version: d.version, dir: versionDir, program: join(versionDir, program.slice(unpacked.length + 1)),
      installedAt: new Date().toISOString(), file: d.file, sha256, verified: !!d.expected,
    };
    const previous = await installedVersion(e.id, root);
    await writeFile(join(home, 'installed.json'), JSON.stringify(installed, null, 2));
    if (previous && previous.dir !== versionDir) { await rm(previous.dir, { recursive: true, force: true }).catch(() => {}); }
    report({ type: 'done', installed });
    return installed;
  } finally {
    await rm(work, { recursive: true, force: true }).catch(() => {});
  }
}

/** Removes an emulator Studio installed (never one the user pointed at). */
export async function uninstall(id: string, root = emulatorsDir()): Promise<void> {
  if (!SAFE.test(id)) { throw new Error(`Bad emulator id ${id}`); }
  const home = join(root, id);
  if (!existsSync(join(home, 'installed.json'))) { throw new Error(`Studio did not install ${id}.`); }
  await rm(home, { recursive: true, force: true });
}

function expand(path: string): string {
  return path.replace(/%([^%]+)%/g, (m, name: string) => process.env[name] ?? process.env[name.toUpperCase()] ?? m);
}

/** Where an emulator already is on this machine: Studio's install, the catalog's usual places, then PATH. */
export async function detect(programs: string[], places: string[] = [], id?: string, root = emulatorsDir()): Promise<string[]> {
  const found: string[] = [];
  const add = async (p: string) => {
    if (found.some(f => f.toLowerCase() === p.toLowerCase())) { return; }
    if (await stat(p).then(s => s.isFile(), () => false)) { found.push(p); }
  };
  if (id) { const i = await installedVersion(id, root); if (i) { found.push(i.program); } }
  for (const place of places) {
    const p = expand(place);
    if (!/%/.test(p)) { await add(p); }
  }
  for (const dir of (process.env.PATH ?? '').split(delimiter).filter(Boolean)) {
    for (const program of programs) { await add(join(dir, program)); }
  }
  return found;
}
