// The emulator catalog: where each emulator a console pack names can be downloaded from. Studio ships one
// (catalog/catalog.json in this repository); the setting console.catalogs adds more (files or https URLs), and a
// later entry for the same emulator replaces an earlier one, so a team can point at its own builds.
//
// An emulator comes from one of:
// - {"type": "github", "repo": "owner/name", "asset": "*win*x64*.zip", "private": true}: the latest release's
//   asset. Private repositories need a GitHub sign-in (Accounts). GitHub's own sha256 digest is checked.
// - {"type": "url", "url": "https://…/emu.zip", "version": "1.2.0", "sha256": "…"}: one fixed download; the
//   sha256 is required.

import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export type Source =
  | { type: 'github'; repo: string; asset?: string; private?: boolean }
  | { type: 'url'; url: string; version: string; sha256: string };

export interface CatalogEmulator {
  id: string;
  name: string;
  description?: string;
  /** Console ids it runs (as the packs name them). */
  consoles: string[];
  source: Source;
  /** The program inside the download (found anywhere in it). */
  program: string;
  /** Places it is often installed by hand, with %VARIABLES%. */
  detect?: string[];
  homepage?: string;
  /** Which catalog it came from. */
  from?: string;
}

export const BUILTIN_CATALOG = resolve(fileURLToPath(new URL('../../../catalog/catalog.json', import.meta.url)));

const ID = /^[a-z0-9][a-z0-9-]{0,39}$/;
const REPO = /^[\w.-]+\/[\w.-]+$/;

/** The entry's problems (none for a usable one). */
export function validateEmulator(e: any): string[] {
  if (!e || typeof e !== 'object') { return ['an entry is not an object']; }
  const where = typeof e.id === 'string' ? e.id : '?';
  const problems: string[] = [];
  if (typeof e.id !== 'string' || !ID.test(e.id)) { problems.push(`${where}: "id" is lowercase letters, digits and dashes`); }
  if (typeof e.name !== 'string' || !e.name) { problems.push(`${where}: "name" is missing`); }
  if (!Array.isArray(e.consoles) || e.consoles.some((c: unknown) => typeof c !== 'string')) { problems.push(`${where}: "consoles" is a list of console ids`); }
  if (typeof e.program !== 'string' || !e.program || /[\\/]/.test(e.program)) { problems.push(`${where}: "program" is the program's file name`); }
  const s = e.source;
  if (s?.type === 'github') {
    if (typeof s.repo !== 'string' || !REPO.test(s.repo)) { problems.push(`${where}: "source.repo" is owner/name`); }
  } else if (s?.type === 'url') {
    if (typeof s.url !== 'string' || !/^https?:\/\//.test(s.url)) { problems.push(`${where}: "source.url" is an http(s) URL`); }
    if (typeof s.version !== 'string' || !s.version) { problems.push(`${where}: "source.version" is missing`); }
    if (typeof s.sha256 !== 'string' || !/^[0-9a-f]{64}$/i.test(s.sha256)) { problems.push(`${where}: "source.sha256" is the download's SHA-256`); }
  } else {
    problems.push(`${where}: "source" is {"type": "github" | "url", …}`);
  }
  return problems;
}

/** Reads one catalog (a file path or an http(s) URL). */
export async function readCatalog(location: string, fetcher: typeof fetch = fetch): Promise<{ emulators: CatalogEmulator[]; problems: string[] }> {
  let text: string;
  try {
    if (/^https?:\/\//i.test(location)) {
      const res = await fetcher(location, { signal: AbortSignal.timeout(15_000) });
      if (!res.ok) { throw new Error(`HTTP ${res.status}`); }
      text = await res.text();
    } else {
      text = await readFile(location, 'utf8');
    }
  } catch (err) {
    return { emulators: [], problems: [`${location}: ${(err as Error).message}`] };
  }
  let value: any;
  try { value = JSON.parse(text); } catch (err) { return { emulators: [], problems: [`${location}: not valid JSON (${(err as Error).message})`] }; }
  const list = Array.isArray(value?.emulators) ? value.emulators : null;
  if (!list) { return { emulators: [], problems: [`${location}: has no "emulators" list`] }; }
  const problems: string[] = [];
  const emulators: CatalogEmulator[] = [];
  for (const e of list) {
    const p = validateEmulator(e);
    if (p.length) { problems.push(...p.map(x => `${location}: ${x}`)); } else { emulators.push({ ...e, from: location }); }
  }
  return { emulators, problems };
}

/** Every catalog in order; later entries replace earlier ones with the same id. */
export async function loadCatalogs(locations: string[], fetcher: typeof fetch = fetch): Promise<{ emulators: CatalogEmulator[]; problems: string[] }> {
  const read = await Promise.all(locations.map(l => readCatalog(l, fetcher)));
  const byId = new Map<string, CatalogEmulator>();
  for (const r of read) { for (const e of r.emulators) { byId.set(e.id, e); } }
  return { emulators: [...byId.values()], problems: read.flatMap(r => r.problems) };
}
