// Console packs: one folder per console, holding console.json (what the console is, its emulators, settings and
// launch configurations) and, optionally, a script the workbench loads when the console is first used. Packs come
// from two places: the ones shipped with Studio (packs/ in this repository) and the ones the user installed
// (<user data>/packs). A user pack with the same id as a shipped one takes its place.

import { cp, mkdir, readdir, readFile, rm, stat } from 'node:fs/promises';
import { isAbsolute, join, normalize, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { userDataDir } from '../files.ts';

export type PackLocation = 'builtin' | 'user';

export interface PackEntry {
  id: string;
  location: PackLocation;
  dir: string;
  /** console.json as written; the workbench reads the rest of it. */
  manifest: Record<string, unknown>;
  /** What is wrong with console.json; a pack with problems is listed but contributes nothing. */
  problems: string[];
  /** A user pack hiding the shipped one of the same id. */
  overrides?: boolean;
}

export const BUILTIN_PACKS = resolve(fileURLToPath(new URL('../../../packs', import.meta.url)));

export function userPacksDir(): string {
  return join(userDataDir(), 'packs');
}

const ID = /^[a-z0-9][a-z0-9-]{0,39}$/;

/** What is wrong with a parsed console.json (nothing for a usable one). */
export function validateManifest(value: unknown): string[] {
  const m = value as Record<string, any> | null;
  if (!m || typeof m !== 'object' || Array.isArray(m)) { return ['console.json is not a JSON object.']; }
  const problems: string[] = [];
  if (typeof m.id !== 'string' || !ID.test(m.id)) { problems.push('"id" is lowercase letters, digits and dashes ("ps2").'); }
  if (typeof m.name !== 'string' || !m.name) { problems.push('"name" is the pack\'s name.'); }
  if (typeof m.version !== 'string' || !/^\d+\.\d+\.\d+/.test(m.version)) { problems.push('"version" is a version like "1.0.0".'); }
  const c = m.console;
  if (!c || typeof c !== 'object') { problems.push('"console" describes the console: {"id", "name", "games"}.'); }
  else {
    if (typeof c.id !== 'string' || !ID.test(c.id)) { problems.push('"console.id" is the id emulators describe it with ("ps2").'); }
    if (typeof c.name !== 'string' || !c.name) { problems.push('"console.name" is the console\'s name.'); }
    if (c.games !== undefined && (!Array.isArray(c.games) || c.games.some((g: unknown) => typeof g !== 'string'))) { problems.push('"console.games" is a list of file extensions.'); }
  }
  if (m.emulators !== undefined && !Array.isArray(m.emulators)) { problems.push('"emulators" is a list.'); }
  for (const [i, e] of (Array.isArray(m.emulators) ? m.emulators : []).entries()) {
    if (!e || typeof e.id !== 'string' || !ID.test(e.id) || typeof e.name !== 'string') { problems.push(`"emulators[${i}]" needs an "id" and a "name".`); }
    else if (!Array.isArray(e.args) || e.args.some((a: unknown) => typeof a !== 'string')) { problems.push(`"emulators[${i}].args" is a list of strings.`); }
  }
  if (m.main !== undefined && (typeof m.main !== 'string' || !isInsidePack('.', m.main))) { problems.push('"main" is a script inside the pack ("main.js").'); }
  return problems;
}

function isInsidePack(dir: string, rel: string): boolean {
  if (isAbsolute(rel)) { return false; }
  const root = resolve(dir);
  const file = normalize(join(root, rel));
  return file.startsWith(root + sep);
}

async function readPack(dir: string, location: PackLocation): Promise<PackEntry | null> {
  let text: string;
  try { text = await readFile(join(dir, 'console.json'), 'utf8'); } catch { return null; }
  let manifest: Record<string, unknown> = {};
  let problems: string[];
  try {
    manifest = JSON.parse(text);
    problems = validateManifest(manifest);
  } catch (err) {
    problems = [`console.json is not valid JSON: ${(err as Error).message}`];
  }
  const id = typeof manifest.id === 'string' ? manifest.id : dir.split(sep).pop() ?? dir;
  return { id, location, dir, manifest, problems };
}

async function packsIn(dir: string, location: PackLocation): Promise<PackEntry[]> {
  let names: string[];
  try { names = (await readdir(dir, { withFileTypes: true })).filter(d => d.isDirectory()).map(d => d.name); } catch { return []; }
  const found = await Promise.all(names.sort().map(n => readPack(join(dir, n), location)));
  return found.filter((p): p is PackEntry => p !== null);
}

/** Every pack, shipped ones first; a user pack replaces a shipped one with its id. */
export async function listPacks(builtinDir = BUILTIN_PACKS, userDir = userPacksDir()): Promise<PackEntry[]> {
  const [builtin, user] = await Promise.all([packsIn(builtinDir, 'builtin'), packsIn(userDir, 'user')]);
  const userIds = new Set(user.map(p => p.id));
  return [
    ...builtin.filter(p => !userIds.has(p.id)),
    ...user.map(p => (builtin.some(b => b.id === p.id) ? { ...p, overrides: true } : p)),
  ];
}

/** A file of a pack, or null when the path leaves the pack's folder. */
export function packFile(pack: PackEntry, rel: string): string | null {
  return isInsidePack(pack.dir, rel) ? normalize(join(pack.dir, rel)) : null;
}

/** Copies a pack folder into the user's packs (replacing an installed copy of it). */
export async function installPack(from: string, userDir = userPacksDir()): Promise<PackEntry> {
  if (!(await stat(from)).isDirectory()) { throw new Error(`${from} is not a folder.`); }
  const source = await readPack(from, 'user');
  if (!source) { throw new Error(`${from} has no console.json, so it is not a console pack.`); }
  if (source.problems.length) { throw new Error(`${from}: ${source.problems.join(' ')}`); }
  const to = join(userDir, source.id);
  if (resolve(from) === resolve(to)) { return { ...source, dir: to }; }
  await mkdir(userDir, { recursive: true });
  await rm(to, { recursive: true, force: true });
  await cp(from, to, { recursive: true });
  return { ...source, dir: to };
}

/** Removes a user pack. Shipped packs can only be disabled. */
export async function uninstallPack(id: string, userDir = userPacksDir()): Promise<void> {
  if (!ID.test(id)) { throw new Error(`No pack ${id}.`); }
  const dir = join(userDir, id);
  try { await stat(join(dir, 'console.json')); } catch { throw new Error(`${id} is not an installed pack (shipped packs can only be disabled).`); }
  await rm(dir, { recursive: true, force: true });
}
