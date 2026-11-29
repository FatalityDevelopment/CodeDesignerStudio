// The workbench's side of installing emulators (server/src/emulators): the catalog with what is installed and the
// latest release of each, installing with progress, uninstalling, and finding emulators already on the machine.

import { signal } from '../../base/signals';
import { getSetting } from '../../platform/configuration';
import { emulatorPath, setEmulatorPath } from '../../platform/consoles';

export const CATALOGS_SETTING = 'console.catalogs';

export interface Installed { id: string; version: string; program: string; dir: string; installedAt: string; verified: boolean }

export interface CatalogEntry {
  id: string;
  name: string;
  description?: string;
  consoles: string[];
  program: string;
  detect?: string[];
  source: { type: 'github'; repo: string; private?: boolean } | { type: 'url'; url: string; version: string };
  installed: Installed | null;
  /** The latest release; null when the repository has none yet, undefined until checked. */
  available?: { version: string; published: string } | null;
  availableError?: string;
  update: boolean;
}

export type InstallProgress =
  | { type: 'resolving' } | { type: 'verifying' } | { type: 'unpacking' }
  | { type: 'downloading'; file: string; received: number; total: number }
  | { type: 'done'; installed: Installed }
  | { type: 'error'; error: string };

export const catalog = signal<CatalogEntry[]>([]);
export const catalogProblems = signal<string[]>([]);
/** Installs under way, by emulator id. */
export const installing = signal<Record<string, InstallProgress>>({});

function extraCatalogs(): string[] {
  return getSetting<string[]>(CATALOGS_SETTING) ?? [];
}

/** Reloads the catalog with each emulator's latest release (the server keeps those 15 minutes; force asks again). */
export async function refreshCatalog(force = false): Promise<void> {
  const q = new URLSearchParams({ catalogs: JSON.stringify(extraCatalogs()), check: force ? 'force' : '1' });
  try {
    const res = await fetch(`/api/emulators?${q}`);
    const body = await res.json();
    if (!res.ok) { throw new Error(body.error ?? `The catalog did not load (${res.status}).`); }
    catalog.set(body.emulators);
    catalogProblems.set(body.problems ?? []);
  } catch (err) {
    catalogProblems.set([(err as Error).message]);
  }
}

export function catalogEntry(id: string): CatalogEntry | undefined {
  return catalog().find(e => e.id === id);
}

/** Installs (or updates) an emulator, then points Studio at it. */
export async function installEmulator(id: string): Promise<Installed> {
  const set = (p: InstallProgress | undefined) => installing.update(s => {
    const { [id]: _, ...rest } = s;
    return p ? { ...rest, [id]: p } : rest;
  });
  set({ type: 'resolving' });
  try {
    const res = await fetch('/api/emulators/install', { method: 'POST', body: JSON.stringify({ id, catalogs: extraCatalogs() }) });
    if (!res.ok || !res.body) { throw new Error((await res.json().catch(() => ({}))).error ?? `Installing failed (${res.status}).`); }
    const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffered = '';
    let installed: Installed | undefined;
    for (;;) {
      const { value, done } = await reader.read();
      if (done) { break; }
      buffered += value;
      const lines = buffered.split('\n');
      buffered = lines.pop() ?? '';
      for (const line of lines.filter(Boolean)) {
        const p = JSON.parse(line) as InstallProgress;
        if (p.type === 'error') { throw new Error(p.error); }
        if (p.type === 'done') { installed = p.installed; }
        set(p);
      }
    }
    if (!installed) { throw new Error('The install stopped before it finished.'); }
    await setEmulatorPath(id, installed.program);
    return installed;
  } finally {
    set(undefined);
    void refreshCatalog();
  }
}

export async function uninstallEmulator(id: string): Promise<void> {
  const entry = catalogEntry(id);
  const res = await fetch('/api/emulators/uninstall', { method: 'POST', body: JSON.stringify({ id }) });
  if (!res.ok) { throw new Error((await res.json().catch(() => ({}))).error ?? `Uninstalling failed (${res.status}).`); }
  // Forget the path only if it pointed into the removed install.
  if (entry?.installed && emulatorPath(id).toLowerCase() === entry.installed.program.toLowerCase()) { await setEmulatorPath(id, undefined); }
  await refreshCatalog();
}

/** Where an emulator already is on this machine (Studio's install, the catalog's usual places, PATH). */
export async function detectEmulator(id: string, programs: string[]): Promise<string[]> {
  const entry = catalogEntry(id);
  const res = await fetch('/api/emulators/detect', {
    method: 'POST', body: JSON.stringify({ id, programs: [...new Set([...programs, ...(entry ? [entry.program] : [])])], places: entry?.detect ?? [] }),
  });
  return res.ok ? (await res.json()).found : [];
}

export interface GithubAccount { source: 'token' | 'gh' | 'none'; login: string | null; masked: string | null }

export async function githubAccount(): Promise<GithubAccount> {
  return (await fetch('/api/accounts/github')).json();
}

export async function setGithubToken(token: string | null): Promise<GithubAccount> {
  const res = await fetch(token ? '/api/accounts/github/token' : '/api/accounts/github/remove', { method: 'POST', body: JSON.stringify({ token }) });
  const body = await res.json();
  if (!res.ok) { throw new Error(body.error); }
  return body;
}

export function progressText(p: InstallProgress): string {
  switch (p.type) {
    case 'resolving': return 'Finding the latest release…';
    case 'downloading': return p.total
      ? `Downloading ${p.file}: ${Math.round((p.received / p.total) * 100)}% of ${(p.total / 2 ** 20).toFixed(1)} MB`
      : `Downloading ${p.file}: ${(p.received / 2 ** 20).toFixed(1)} MB`;
    case 'verifying': return 'Checking the download…';
    case 'unpacking': return 'Unpacking…';
    case 'done': return `Installed ${p.installed.version}.`;
    case 'error': return p.error;
  }
}
