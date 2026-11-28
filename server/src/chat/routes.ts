// The chat's and the accounts screen's routes (behind the origin check in main.ts).
//
//   GET  /api/accounts?claudePath=           Claude Code's install and login, the API key (masked), Codex
//   POST /api/accounts/anthropic-key         {key}: store the key (this machine only)
//   POST /api/accounts/anthropic-key/remove
//   POST /api/accounts/claude/logout         `claude auth logout`
//   GET  /api/chats                          saved chats, newest first
//   POST /api/chats/delete?id=
//   WS   /api/chat?id=                       one chat: snapshot, then items and state as they change;
//                                            {type:'send', text, options} / {type:'interrupt'} /
//                                            {type:'answer', id, decision}

import { existsSync } from 'node:fs';
import { join } from 'node:path';
import type { IncomingMessage, ServerResponse } from 'node:http';
import type { WebSocket } from 'ws';
import { anthropicKeySummary, isPlausibleAnthropicKey, setAnthropicKey } from './accounts.ts';
import { claudeLoginWindow, claudeLogout, claudeStatus } from './claudeCli.ts';
import { chatSession, deleteChat, isChatId, listChats, parseOptions } from './session.ts';
import { claudeCapabilities } from './capabilities.ts';
import { createCustomization, listCustomizations } from './customizations.ts';
import { addMcpServer, listMcpServers, redact, removeMcpServer, validateNew, type McpServerConfig } from '../mcp/config.ts';
import { checkMcpServer } from '../mcp/health.ts';

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(body));
}

async function readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
  let body = '';
  for await (const chunk of req) {
    body += chunk;
    if (body.length > 64 * 1024) { throw new Error('Request too large'); }
  }
  try { return JSON.parse(body || '{}'); } catch { return {}; }
}

function onPath(exe: string): boolean {
  const windows = process.platform === 'win32';
  return (process.env.PATH ?? '').split(windows ? ';' : ':').some(dir => dir && (existsSync(join(dir, exe)) || (windows && existsSync(join(dir, `${exe}.cmd`)))));
}

export async function handleChatRoutes(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  const route = `${req.method} ${url.pathname}`;
  try {
    switch (route) {
      case 'GET /api/accounts': {
        const [claude, key] = await Promise.all([claudeStatus(url.searchParams.get('claudePath')), anthropicKeySummary()]);
        json(res, 200, { claude, anthropicKey: key, codex: { installed: onPath(process.platform === 'win32' ? 'codex.exe' : 'codex') || onPath('codex') } });
        return true;
      }
      case 'POST /api/accounts/anthropic-key': {
        const key = String((await readJson(req)).key ?? '');
        if (!isPlausibleAnthropicKey(key)) { json(res, 400, { error: 'That does not look like an Anthropic API key (sk-ant-…).' }); return true; }
        await setAnthropicKey(key);
        json(res, 200, await anthropicKeySummary());
        return true;
      }
      case 'POST /api/accounts/anthropic-key/remove':
        await setAnthropicKey(null);
        json(res, 200, await anthropicKeySummary());
        return true;
      case 'POST /api/accounts/claude/login':
        json(res, 200, { started: claudeLoginWindow(url.searchParams.get('claudePath')) });
        return true;
      case 'POST /api/accounts/claude/logout':
        json(res, 200, { ok: await claudeLogout(url.searchParams.get('claudePath')) });
        return true;
      case 'GET /api/claude/capabilities': {
        const q = url.searchParams;
        try {
          json(res, 200, await claudeCapabilities({
            claudePath: q.get('claudePath') || null, cwd: q.get('cwd') || null,
            auth: q.get('auth') === 'apiKey' ? 'apiKey' : 'subscription', refresh: q.get('refresh') === '1',
          }));
        } catch (err) { json(res, 503, { error: (err as Error).message }); }
        return true;
      }
      case 'GET /api/claude/customizations':
        json(res, 200, await listCustomizations(url.searchParams.get('cwd') || null));
        return true;
      case 'POST /api/claude/customizations/create': {
        const b = await readJson(req);
        const kind = b.kind === 'agent' || b.kind === 'skill' || b.kind === 'instructions' ? b.kind : null;
        const scope = b.scope === 'project' ? 'project' : 'user';
        if (!kind) { json(res, 400, { error: 'Unknown kind.' }); return true; }
        try {
          json(res, 200, { path: await createCustomization(kind, scope, typeof b.cwd === 'string' ? b.cwd : null, String(b.name ?? ''), String(b.description ?? '')) });
        } catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      }
      case 'GET /api/mcp/servers':
        json(res, 200, (await listMcpServers(url.searchParams.get('cwd') || null)).map(redact));
        return true;
      case 'POST /api/mcp/check': {
        const b = await readJson(req);
        let server: McpServerConfig | undefined;
        if (b.server && typeof b.server === 'object') {
          // A server the app defines itself (Ps2Emulator), not in Claude Code's configuration.
          const s = b.server as McpServerConfig;
          server = { ...s, scope: 'user', name: String(s.name ?? 'server') };
          const problem = validateNew(server);
          if (problem) { json(res, 400, { error: problem }); return true; }
        } else {
          server = (await listMcpServers(typeof b.cwd === 'string' ? b.cwd : null)).find(s => s.name === b.name && s.scope === b.scope);
        }
        if (!server) { json(res, 404, { error: 'No such server.' }); return true; }
        json(res, 200, await checkMcpServer(server));
        return true;
      }
      case 'POST /api/mcp/add': {
        const b = await readJson(req);
        const s = (b.server ?? {}) as McpServerConfig;
        const server: McpServerConfig = s.type === 'stdio'
          ? { name: String(s.name ?? ''), scope: s.scope, type: 'stdio', command: String(s.command ?? ''), args: Array.isArray(s.args) ? s.args.map(String) : [], env: s.env ?? {} }
          : { name: String(s.name ?? ''), scope: s.scope, type: s.type, url: String(s.url ?? ''), headers: s.headers ?? {} };
        const problem = validateNew(server);
        if (problem) { json(res, 400, { error: problem }); return true; }
        try {
          await addMcpServer(server, typeof b.cwd === 'string' ? b.cwd : null, typeof b.claudePath === 'string' && b.claudePath ? b.claudePath : null);
          json(res, 200, {});
        } catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      }
      case 'POST /api/mcp/remove': {
        const b = await readJson(req);
        const scope = (['user', 'local', 'project'] as const).find(x => x === b.scope);
        if (!scope || typeof b.name !== 'string') { json(res, 400, { error: 'Name and scope are needed.' }); return true; }
        try {
          await removeMcpServer(b.name, scope, typeof b.cwd === 'string' ? b.cwd : null, typeof b.claudePath === 'string' && b.claudePath ? b.claudePath : null);
          json(res, 200, {});
        } catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      }
      case 'GET /api/chats':
        json(res, 200, await listChats());
        return true;
      case 'POST /api/chats/delete': {
        const id = url.searchParams.get('id');
        if (!isChatId(id)) { json(res, 400, { error: 'bad chat id' }); return true; }
        await deleteChat(id);
        json(res, 200, {});
        return true;
      }
      default:
        return false;
    }
  } catch (err) {
    json(res, 500, { error: err instanceof Error ? err.message : String(err) });
    return true;
  }
}

export async function attachChat(socket: WebSocket, id: string | null): Promise<void> {
  if (!isChatId(id)) { socket.close(); return; }
  const session = await chatSession(id);
  session.attach(socket);
  socket.on('message', raw => {
    let message: { type?: string; text?: unknown; options?: unknown; id?: unknown; decision?: unknown };
    try { message = JSON.parse(String(raw)); } catch { return; }
    if (message.type === 'send' && typeof message.text === 'string' && message.text.trim()) {
      void session.send(message.text, parseOptions(message.options));
    } else if (message.type === 'interrupt') {
      session.interrupt();
    } else if (message.type === 'answer' && typeof message.id === 'string'
      && (message.decision === 'allow' || message.decision === 'always' || message.decision === 'deny')) {
      session.answer(message.id, message.decision);
    }
  });
}
