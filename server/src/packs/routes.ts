// The console pack routes (packs.ts).
//
//   GET  /api/packs                     every pack: {id, location, dir, manifest, problems, overrides?}
//   GET  /api/packs/<id>/files/<path>   a file of a pack (its script, pictures)
//   POST /api/packs/install             {path}: copy a pack folder into the user's packs
//   POST /api/packs/uninstall           {id}: remove a user pack

import { readFile } from 'node:fs/promises';
import type { IncomingMessage, ServerResponse } from 'node:http';
import { extname } from 'node:path';
import { installPack, listPacks, packFile, uninstallPack } from './packs.ts';

const TYPES: Record<string, string> = {
  '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json',
  '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.webp': 'image/webp', '.md': 'text/markdown; charset=utf-8',
};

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

export async function handlePackRoutes(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  if (url.pathname !== '/api/packs' && !url.pathname.startsWith('/api/packs/')) { return false; }
  try {
    const route = `${req.method} ${url.pathname}`;
    if (route === 'GET /api/packs') { json(res, 200, await listPacks()); return true; }
    if (route === 'POST /api/packs/install') {
      const { path } = await readJson(req);
      if (typeof path !== 'string' || !path) { json(res, 400, { error: 'Which folder? {path}' }); return true; }
      json(res, 200, await installPack(path));
      return true;
    }
    if (route === 'POST /api/packs/uninstall') {
      const { id } = await readJson(req);
      if (typeof id !== 'string') { json(res, 400, { error: 'Which pack? {id}' }); return true; }
      await uninstallPack(id);
      json(res, 200, { ok: true });
      return true;
    }
    const file = /^\/api\/packs\/([^/]+)\/files\/(.+)$/.exec(url.pathname);
    if (req.method === 'GET' && file) {
      const pack = (await listPacks()).find(p => p.id === decodeURIComponent(file[1]));
      const path = pack && packFile(pack, decodeURIComponent(file[2]));
      if (!path) { json(res, 404, { error: 'not found' }); return true; }
      try {
        const body = await readFile(path);
        res.writeHead(200, { 'Content-Type': TYPES[extname(path).toLowerCase()] ?? 'application/octet-stream', 'Cache-Control': 'no-store' }).end(body);
      } catch {
        json(res, 404, { error: 'not found' });
      }
      return true;
    }
    json(res, 404, { error: 'not found' });
  } catch (err) {
    json(res, 400, { error: (err as Error).message });
  }
  return true;
}
