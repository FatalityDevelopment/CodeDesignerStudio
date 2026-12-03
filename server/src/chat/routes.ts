// The chat's and the accounts screen's routes (behind the origin check in main.ts).
//
//   GET  /api/accounts?claudePath=           Claude Code's install and login, the API key (masked), Codex
//   POST /api/accounts/anthropic-key         {key}: store the key (this machine only)
//   POST /api/accounts/anthropic-key/remove
//   POST /api/accounts/claude/logout?account=          `claude auth logout` (of an added account, or the default)
//   POST /api/accounts/claude/login?account=&email=    `claude auth login` in its own console window
//   POST /api/accounts/claude/add            {label}: another Claude account, with a configuration folder of its own
//   POST /api/accounts/claude/rename         {account, label};  POST …/remove?account=  (claudeAccounts.ts)
//   GET  /api/claude/capabilities            Claude Code's models, agents and commands
//   GET  /api/claude/customizations          agents, skills, commands, CLAUDE.md;  POST …/create
//   GET  /api/claude/hooks                   hooks in the settings files;  POST …/add, …/remove
//   GET  /api/mcp/servers                    Claude Code's MCP servers;  POST /api/mcp/check, …/add, …/remove
//   GET  /api/mcp/builtin                    the servers Code Designer adds to every chat itself (studio)
//   POST /api/chat/attachment                a pasted image, saved for Claude to read
//   GET  /api/chat/original?id=&turn=&path=  a file's content before a turn changed it (for the diff)
//   POST /api/chat/usage?id=                 {options}: what fills the chat's context, and session usage
//   GET  /api/chats                          saved chats, newest first
//   POST /api/chats/delete?id=
//   WS   /api/chat?id=                       one chat: snapshot, then items and state as they change;
//                                            {type:'send', text, options, images?} (queued while busy) /
//                                            {type:'unqueue', id} / {type:'interrupt'} /
//                                            {type:'answer', id, decision, answers?, mode?, message?} /
//                                            {type:'keep'|'undo', turn, path?} / {type:'restore', id}
//   GET  /api/chat/image?name=               an image of a chat (a tool result's, or one sent; images.ts)

import { randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { imagesDir, isImageName, mediaTypeOf } from './images.ts';
import { join } from 'node:path';
import { userDataDir } from '../files.ts';
import type { IncomingMessage, ServerResponse } from 'node:http';
import type { WebSocket } from 'ws';
import { anthropicKeySummary, isPlausibleAnthropicKey, setAnthropicKey } from './accounts.ts';
import { claudeLoginWindow, claudeLogout, claudeStatus } from './claudeCli.ts';
import { addClaudeAccount, configDirFor, listClaudeAccounts, removeClaudeAccount, renameClaudeAccount } from './claudeAccounts.ts';
import { chatSession, deleteChat, isChatId, listChats, parseOptions, studioMcpServer } from './session.ts';
import { claudeCapabilities } from './capabilities.ts';
import { createCustomization, listCustomizations } from './customizations.ts';
import { addHook, listHooks, removeHook, validateHook, HOOK_EVENTS, type HookScope } from './hooks.ts';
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
        const claudePath = url.searchParams.get('claudePath');
        const added = await listClaudeAccounts();
        const [claude, key, statuses] = await Promise.all([
          claudeStatus(claudePath), anthropicKeySummary(),
          Promise.all(added.map(async a => ({ ...a, status: await claudeStatus(claudePath, await configDirFor(a.id)) }))),
        ]);
        json(res, 200, {
          claude, claudeAccounts: statuses, anthropicKey: key,
          codex: { installed: onPath(process.platform === 'win32' ? 'codex.exe' : 'codex') || onPath('codex') },
        });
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
      case 'POST /api/accounts/claude/login': {
        const q = url.searchParams;
        const dir = await configDirFor(q.get('account'));
        json(res, 200, { started: claudeLoginWindow(q.get('claudePath'), dir, q.get('email') ?? undefined) });
        return true;
      }
      case 'POST /api/accounts/claude/logout':
        json(res, 200, { ok: await claudeLogout(url.searchParams.get('claudePath'), await configDirFor(url.searchParams.get('account'))) });
        return true;
      case 'POST /api/accounts/claude/add':
        try { json(res, 200, await addClaudeAccount(String((await readJson(req)).label ?? ''))); }
        catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      case 'POST /api/accounts/claude/rename': {
        const b = await readJson(req);
        await renameClaudeAccount(String(b.account ?? ''), String(b.label ?? ''));
        json(res, 200, {});
        return true;
      }
      case 'POST /api/accounts/claude/remove': {
        const id = url.searchParams.get('account') ?? '';
        const dir = await configDirFor(id);
        if (dir) { await claudeLogout(url.searchParams.get('claudePath'), dir); }
        await removeClaudeAccount(id);
        json(res, 200, {});
        return true;
      }
      case 'GET /api/claude/capabilities': {
        const q = url.searchParams;
        try {
          json(res, 200, await claudeCapabilities({
            claudePath: q.get('claudePath') || null, cwd: q.get('cwd') || null,
            auth: q.get('auth') === 'apiKey' ? 'apiKey' : 'subscription', refresh: q.get('refresh') === '1',
            configDir: await configDirFor(q.get('account')),
          }));
        } catch (err) { json(res, 503, { error: (err as Error).message }); }
        return true;
      }
      case 'GET /api/claude/customizations':
        json(res, 200, await listCustomizations(url.searchParams.get('cwd') || null));
        return true;
      case 'POST /api/claude/customizations/create': {
        const b = await readJson(req);
        const kind = b.kind === 'agent' || b.kind === 'skill' || b.kind === 'command' || b.kind === 'instructions' ? b.kind : null;
        const scope = b.scope === 'project' ? 'project' : 'user';
        if (!kind) { json(res, 400, { error: 'Unknown kind.' }); return true; }
        try {
          json(res, 200, { path: await createCustomization(kind, scope, typeof b.cwd === 'string' ? b.cwd : null, String(b.name ?? ''), String(b.description ?? '')) });
        } catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      }
      case 'GET /api/claude/hooks':
        json(res, 200, { ...(await listHooks(url.searchParams.get('cwd') || null)), events: HOOK_EVENTS });
        return true;
      case 'POST /api/claude/hooks/add': {
        const b = await readJson(req);
        const scope = (['user', 'project', 'local'] as HookScope[]).find(s => s === b.scope) ?? 'user';
        const timeout = typeof b.timeout === 'number' ? b.timeout : undefined;
        const problem = validateHook(String(b.event ?? ''), String(b.command ?? ''), timeout);
        if (problem) { json(res, 400, { error: problem }); return true; }
        try { await addHook(scope, typeof b.cwd === 'string' ? b.cwd : null, String(b.event), String(b.matcher ?? ''), String(b.command), timeout); json(res, 200, {}); }
        catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      }
      case 'POST /api/claude/hooks/remove': {
        const b = await readJson(req);
        const scope = (['user', 'project', 'local'] as HookScope[]).find(s => s === b.scope);
        if (!scope || typeof b.group !== 'number' || typeof b.index !== 'number') { json(res, 400, { error: 'Which hook?' }); return true; }
        try { await removeHook(scope, typeof b.cwd === 'string' ? b.cwd : null, String(b.event ?? ''), b.group, b.index); json(res, 200, {}); }
        catch (err) { json(res, 400, { error: (err as Error).message }); }
        return true;
      }
      case 'GET /api/mcp/servers':
        json(res, 200, (await listMcpServers(url.searchParams.get('cwd') || null)).map(redact));
        return true;
      case 'GET /api/mcp/builtin': {
        const studio = studioMcpServer();
        json(res, 200, { studio: studio ? { command: studio.command, args: studio.args } : null });
        return true;
      }
      case 'POST /api/mcp/check': {
        const b = await readJson(req);
        let server: McpServerConfig | undefined;
        const studio = studioMcpServer();
        if (b.builtin === 'studio' && studio) {
          server = { name: 'studio', scope: 'user', type: 'stdio', command: studio.command, args: studio.args };
        } else if (b.server && typeof b.server === 'object') {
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
      case 'POST /api/chat/attachment': {
        // A pasted image, saved where Claude can read it; the message names the file.
        const type = String(req.headers['content-type'] ?? '').split(';')[0];
        const ext = ({ 'image/png': 'png', 'image/jpeg': 'jpg', 'image/gif': 'gif', 'image/webp': 'webp' } as Record<string, string>)[type];
        if (!ext) { json(res, 400, { error: 'Only PNG, JPEG, GIF and WebP images can be attached.' }); return true; }
        const chunks: Buffer[] = [];
        let size = 0;
        for await (const chunk of req) {
          size += (chunk as Buffer).length;
          if (size > 20 * 1024 * 1024) { json(res, 413, { error: 'Images over 20 MiB cannot be attached.' }); return true; }
          chunks.push(chunk as Buffer);
        }
        const dir = join(userDataDir(), 'attachments');
        await mkdir(dir, { recursive: true });
        const path = join(dir, `${Date.now().toString(36)}-${randomBytes(4).toString('hex')}.${ext}`);
        await writeFile(path, Buffer.concat(chunks));
        json(res, 200, { path });
        return true;
      }
      case 'GET /api/chat/image': {
        const name = url.searchParams.get('name');
        if (!isImageName(name)) { json(res, 400, { error: 'bad image name' }); return true; }
        try {
          const body = await readFile(join(imagesDir(), name));
          res.writeHead(200, { 'Content-Type': mediaTypeOf(name), 'Cache-Control': 'private, max-age=31536000, immutable' }).end(body);
        } catch { json(res, 404, { error: 'This image is no longer kept.' }); }
        return true;
      }
      case 'GET /api/chat/original': {
        const q = url.searchParams;
        const id = q.get('id');
        if (!isChatId(id)) { json(res, 400, { error: 'bad chat id' }); return true; }
        const original = (await chatSession(id)).original(Number(q.get('turn')), String(q.get('path') ?? ''));
        if (original === undefined) { json(res, 404, { error: 'The content before this change is no longer known (the server restarted).' }); return true; }
        json(res, 200, { original });
        return true;
      }
      case 'POST /api/chat/usage': {
        const id = url.searchParams.get('id');
        if (!isChatId(id)) { json(res, 400, { error: 'bad chat id' }); return true; }
        const b = await readJson(req);
        try { json(res, 200, await (await chatSession(id)).usage(parseOptions(b.options))); }
        catch (err) { json(res, 503, { error: (err as Error).message }); }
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
    let message: {
      type?: string; text?: unknown; options?: unknown; id?: unknown; decision?: unknown; turn?: unknown; path?: unknown;
      images?: unknown; answers?: unknown; mode?: unknown; message?: unknown;
    };
    try { message = JSON.parse(String(raw)); } catch { return; }
    if (message.type === 'send' && typeof message.text === 'string' && message.text.trim()) {
      const images = Array.isArray(message.images) ? message.images.filter((p): p is string => typeof p === 'string') : [];
      void session.send(message.text, parseOptions(message.options), images);
    } else if (message.type === 'unqueue' && typeof message.id === 'string') {
      session.unqueue(message.id);
    } else if ((message.type === 'keep' || message.type === 'undo') && typeof message.turn === 'number') {
      const path = typeof message.path === 'string' ? message.path : null;
      void (message.type === 'keep' ? session.keep(message.turn, path) : session.undo(message.turn, path));
    } else if (message.type === 'restore' && typeof message.id === 'string') {
      void session.restore(message.id);
    } else if (message.type === 'interrupt') {
      session.interrupt();
    } else if (message.type === 'answer' && typeof message.id === 'string'
      && (message.decision === 'allow' || message.decision === 'always' || message.decision === 'deny')) {
      const answers = message.answers && typeof message.answers === 'object' && !Array.isArray(message.answers)
        ? Object.fromEntries(Object.entries(message.answers as Record<string, unknown>).filter(([, v]) => typeof v === 'string').map(([k, v]) => [k.slice(0, 2000), String(v).slice(0, 4000)]))
        : undefined;
      session.answer(message.id, message.decision, {
        answers, mode: typeof message.mode === 'string' ? message.mode : undefined,
        message: typeof message.message === 'string' ? message.message.slice(0, 4000) : undefined,
      });
    }
  });
}
