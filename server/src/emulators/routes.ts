// The emulator routes: the catalog, installing, finding emulators already on the machine, and the GitHub sign-in
// for private releases.
//
//   GET  /api/emulators?catalogs=[…]&check=1   the catalog's emulators, what is installed, and (check=1) the latest
//                                              release of each (cached for 15 minutes)
//   POST /api/emulators/install                {id, catalogs}: install; answers with progress, one JSON per line
//   POST /api/emulators/uninstall              {id}: remove an emulator Studio installed
//   POST /api/emulators/detect                 {id?, programs, places?}: where it already is on this machine
//   GET  /api/accounts/github                  the sign-in in use: {source: token|gh|none, login, masked}
//   POST /api/accounts/github/token            {token}: save a token (this machine only)
//   POST /api/accounts/github/remove           forget the saved token

import type { IncomingMessage, ServerResponse } from 'node:http';
import { maskKey, setGithubToken } from '../chat/accounts.ts';
import { BUILTIN_CATALOG, loadCatalogs, type CatalogEmulator } from './catalog.ts';
import { forgetGhToken, githubAuth, githubLogin, latestRelease } from './github.ts';
import { compareVersions, detect, install, installedVersion, uninstall } from './installer.ts';

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(body));
}

async function readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
  let body = '';
  for await (const chunk of req) {
    body += chunk;
    if (body.length > 1 << 20) { throw new Error('Request too large'); }
  }
  return body ? JSON.parse(body) as Record<string, unknown> : {};
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === 'string' && !!v) : [];
}

function catalogs(extra: unknown): string[] {
  return [BUILTIN_CATALOG, ...strings(extra)];
}

const latestCache = new Map<string, { at: number; value: { version: string; published: string } | null; error?: string }>();

async function latest(e: CatalogEmulator, force: boolean) {
  if (e.source.type === 'url') { return { version: e.source.version, published: '' }; }
  const key = `${e.source.repo}`;
  const hit = latestCache.get(key);
  if (hit && !force && Date.now() - hit.at < 15 * 60_000) {
    if (hit.error) { throw new Error(hit.error); }
    return hit.value;
  }
  try {
    const r = await latestRelease(e.source.repo, await githubAuth());
    const value = r ? { version: r.tag, published: r.published } : null;
    latestCache.set(key, { at: Date.now(), value });
    return value;
  } catch (err) {
    latestCache.set(key, { at: Date.now(), value: null, error: (err as Error).message });
    throw err;
  }
}

async function githubSummary() {
  const auth = await githubAuth();
  const login = await githubLogin(auth).catch(() => null);
  return { source: auth.source, login, masked: auth.source === 'token' ? maskKey(auth.token) : null };
}

export async function handleEmulatorRoutes(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  const route = `${req.method} ${url.pathname}`;
  if (!url.pathname.startsWith('/api/emulators') && !url.pathname.startsWith('/api/accounts/github')) { return false; }
  try {
    switch (route) {
      case 'GET /api/emulators': {
        const extra = JSON.parse(url.searchParams.get('catalogs') ?? '[]');
        const check = url.searchParams.get('check');
        const { emulators, problems } = await loadCatalogs(catalogs(extra));
        const out = await Promise.all(emulators.map(async e => {
          const installed = await installedVersion(e.id);
          let available: { version: string; published: string } | null | undefined;
          let availableError: string | undefined;
          if (check) {
            try { available = await latest(e, check === 'force'); } catch (err) { availableError = (err as Error).message; }
          }
          const update = !!(installed && available && compareVersions(available.version, installed.version) > 0);
          return { ...e, installed, available, availableError, update };
        }));
        json(res, 200, { emulators: out, problems });
        return true;
      }
      case 'POST /api/emulators/install': {
        const b = await readJson(req);
        const { emulators } = await loadCatalogs(catalogs(b.catalogs));
        const e = emulators.find(x => x.id === b.id);
        if (!e) { json(res, 404, { error: `No emulator ${String(b.id)} in the catalog.` }); return true; }
        res.writeHead(200, { 'Content-Type': 'application/x-ndjson', 'Cache-Control': 'no-store' });
        try {
          await install(e, p => res.write(`${JSON.stringify(p)}\n`));
          latestCache.delete(e.source.type === 'github' ? e.source.repo : e.id);
        } catch (err) {
          res.write(`${JSON.stringify({ type: 'error', error: (err as Error).message })}\n`);
        }
        res.end();
        return true;
      }
      case 'POST /api/emulators/uninstall': {
        const b = await readJson(req);
        await uninstall(String(b.id));
        json(res, 200, { ok: true });
        return true;
      }
      case 'POST /api/emulators/detect': {
        const b = await readJson(req);
        json(res, 200, { found: await detect(strings(b.programs), strings(b.places), typeof b.id === 'string' ? b.id : undefined) });
        return true;
      }
      case 'GET /api/accounts/github':
        json(res, 200, await githubSummary());
        return true;
      case 'POST /api/accounts/github/token': {
        const { token } = await readJson(req);
        if (typeof token !== 'string' || !/^[\w-]{20,}$/.test(token.trim())) { json(res, 400, { error: 'That does not look like a GitHub token (ghp_…, github_pat_…).' }); return true; }
        await setGithubToken(token);
        latestCache.clear();
        json(res, 200, await githubSummary());
        return true;
      }
      case 'POST /api/accounts/github/remove':
        await setGithubToken(null);
        forgetGhToken();
        latestCache.clear();
        json(res, 200, await githubSummary());
        return true;
      default:
        return false;
    }
  } catch (err) {
    json(res, 400, { error: (err as Error).message });
    return true;
  }
}
