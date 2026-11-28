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
import { claudeLogout, claudeStatus } from './claudeCli.ts';
import { chatSession, deleteChat, isChatId, listChats, parseOptions } from './session.ts';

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
      case 'POST /api/accounts/claude/logout':
        json(res, 200, { ok: await claudeLogout(url.searchParams.get('claudePath')) });
        return true;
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
