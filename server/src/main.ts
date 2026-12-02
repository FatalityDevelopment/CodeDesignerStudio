// The workbench's local server: integrated terminals over WebSockets, the shell profiles, the file system
// (files.ts), the AI chat (chat/: Claude Code sessions and the accounts), the emulator connection (console/:
// the Console Debug Protocol), the console packs (packs/), installing emulators (emulators/), Windows integration (shell/: opening double-clicked
// workspaces) and, once `npm run build` has run in
// web/, the built workbench itself. Listens on loopback only.
//
//   node src/main.ts [--port 5181]

import { handleArtRoutes } from './art.ts';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join, normalize, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { WebSocketServer } from 'ws';
import { isAllowedRequest, type Allowed } from './security.ts';
import { attachTerminal, detectProfiles } from './terminal.ts';
import { attachWatcher, handleFiles } from './files.ts';
import { attachChat, handleChatRoutes } from './chat/routes.ts';
import { setStudioServer } from './chat/session.ts';
import { attachConsoleEvents, attachConsoleFrames, handleConsoleRoutes } from './console/routes.ts';
import { startBridge } from './console/bridge.ts';
import { handlePackRoutes } from './packs/routes.ts';
import { handleEmulatorRoutes } from './emulators/routes.ts';
import { attachWorkbench } from './shell/openRequests.ts';
import { handleShellRoutes } from './shell/routes.ts';

const DEV_PORT = 5180;
const portArg = process.argv.indexOf('--port');
const port = Number(portArg >= 0 ? process.argv[portArg + 1] : process.env.PORT ?? 5181);
const allowed: Allowed = { ports: [port, DEV_PORT] };
// Every chat gets the studio MCP server: Claude uses the workbench through it (mcp/studio.ts).
setStudioServer({ command: process.execPath, args: [fileURLToPath(new URL('./mcp/studio.ts', import.meta.url)), '--port', String(port)] });
const webRoot = resolve(fileURLToPath(new URL('../../web/dist', import.meta.url)));
const profiles = detectProfiles();

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json',
  '.svg': 'image/svg+xml', '.png': 'image/png', '.ttf': 'font/ttf', '.woff2': 'font/woff2', '.ico': 'image/x-icon',
};

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(body));
}

async function serveStatic(req: IncomingMessage, res: ServerResponse): Promise<void> {
  const path = decodeURIComponent(new URL(req.url ?? '/', 'http://x').pathname);
  const file = normalize(join(webRoot, path === '/' ? 'index.html' : path));
  if (file !== webRoot && !file.startsWith(webRoot + sep)) { res.writeHead(403).end(); return; }
  try {
    const body = await readFile(file);
    res.writeHead(200, { 'Content-Type': TYPES[extname(file)] ?? 'application/octet-stream' }).end(body);
  } catch {
    // Unknown paths are the single-page app's; without a build there is nothing to serve.
    try {
      res.writeHead(200, { 'Content-Type': TYPES['.html'] }).end(await readFile(join(webRoot, 'index.html')));
    } catch {
      res.writeHead(404, { 'Content-Type': 'text/plain' }).end('The workbench is not built: run npm run build in web/, or npm run dev there.');
    }
  }
}

const server = createServer(async (req, res) => {
  if (!isAllowedRequest(req.headers, allowed)) { res.writeHead(403).end(); return; }
  const url = new URL(req.url ?? '/', 'http://x');
  const path = url.pathname;
  if (path === '/api/health') { json(res, 200, { ok: true }); return; }
  if (path === '/api/terminal/profiles') { json(res, 200, profiles); return; }
  if (await handleFiles(req, res, url)) { return; }
  if (await handleEmulatorRoutes(req, res, url)) { return; }
  if (await handleShellRoutes(req, res, url, port)) { return; }
  if (await handleChatRoutes(req, res, url)) { return; }
  if (await handleConsoleRoutes(req, res, url)) { return; }
  if (await handlePackRoutes(req, res, url)) { return; }
  if (await handleArtRoutes(req, res, url)) { return; }
  if (path.startsWith('/api/')) { json(res, 404, { error: 'not found' }); return; }
  void serveStatic(req, res);
});

const sockets = new WebSocketServer({ noServer: true, maxPayload: 1 << 20 });

server.on('upgrade', (req, socket, head) => {
  const url = new URL(req.url ?? '/', 'http://x');
  const known = ['/api/terminal', '/api/fs/watch', '/api/chat', '/api/console/events', '/api/console/frames', '/api/workbench'].includes(url.pathname);
  if (!known || !isAllowedRequest(req.headers, allowed)) {
    socket.write('HTTP/1.1 403 Forbidden\r\n\r\n');
    socket.destroy();
    return;
  }
  sockets.handleUpgrade(req, socket, head, ws => {
    if (url.pathname === '/api/fs/watch') { attachWatcher(ws, url.searchParams.get('path')); return; }
    if (url.pathname === '/api/chat') { void attachChat(ws, url.searchParams.get('id')); return; }
    if (url.pathname === '/api/console/events') { attachConsoleEvents(ws); return; }
    if (url.pathname === '/api/workbench') { attachWorkbench(ws); return; }
    if (url.pathname === '/api/console/frames') {
      attachConsoleFrames(ws, Math.min(60, Math.max(1, Number(url.searchParams.get('fps')) || 30)));
      return;
    }
    attachTerminal(ws, {
      profile: url.searchParams.get('profile'),
      cols: url.searchParams.get('cols'),
      rows: url.searchParams.get('rows'),
      cwd: url.searchParams.get('cwd'),
    }, profiles);
  });
});

// Scripts written for Code Designer's PCSX2 bridge reach the connected emulator through this one.
startBridge();

server.listen(port, '127.0.0.1', () => {
  console.log(`Code Designer server on http://127.0.0.1:${port} (shells: ${profiles.map(p => p.name).join(', ') || 'none'})`);
});
