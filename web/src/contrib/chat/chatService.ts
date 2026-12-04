// The chat's client side: which chat is open, its items as the server streams them (server/src/chat), and the
// actions the panel takes (send, stop, answer an approval, new chat, switch chat). The options sent with each
// message come from the settings (chat.*), so the accounts screen and the Settings editor drive them.

import { chosenAccount } from '../accounts/claudeAccounts';
import { signal } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { getSetting } from '../../platform/configuration';
import { connectedEmulator } from '../console/consoleService';
import { emulatorMcpServers } from '../../platform/consoles';
import { workspaceFolder } from '../files/workspace';

/** As server/src/chat/transcript.ts defines them. */
export type ChatItem =
  | { kind: 'user'; id: string; text: string; images?: string[]; queued?: boolean }
  | { kind: 'text'; id: string; text: string; parent: string | null }
  | { kind: 'thinking'; id: string; text: string; parent: string | null }
  | {
    kind: 'tool'; id: string; name: string; input: unknown; status: 'running' | 'done' | 'error'; result?: string; parent: string | null;
    resultTokens?: number;
    /** Images in its result (see imageUrl). */
    images?: string[];
  }
  | { kind: 'permission'; id: string; toolName: string; input: unknown; status: 'pending' | 'allowed' | 'denied'; answers?: Record<string, string> }
  | {
    kind: 'result'; id: string; isError: boolean; text?: string; costUsd?: number; durationMs?: number; turns?: number;
    inputTokens?: number; outputTokens?: number;
    uncachedTokens?: number; cacheReadTokens?: number; cacheWriteTokens?: number;
    contextTokens?: number; contextWindow?: number;
    models?: Array<{ model: string; inputTokens: number; outputTokens: number; costUsd?: number }>;
  }
  | { kind: 'hook'; id: string; event: string; name: string; status: 'running' | 'done' | 'error'; output?: string }
  | {
    kind: 'edits'; id: string; turn: number; userItemId: string;
    files: Array<{ path: string; status: 'changed' | 'kept' | 'undone'; created: boolean }>;
  }
  | { kind: 'notice'; id: string; level: 'info' | 'error'; text: string };

export interface ChatSummary { id: string; title: string; updated: number }
export interface ChatState {
  id: string; title: string; busy: boolean; model: string | null;
  mcpServers?: Array<{ name: string; status: string }>;
  /** The tools Claude Code offers in this chat, as its start-up report lists them. */
  tools?: string[];
}

/** Something attached to the next message: a file, the editor's selection, or a pasted image. */
export interface Attachment {
  kind: 'file' | 'selection' | 'image';
  path: string;
  label: string;
  /** For a selection: its lines and text. */
  lines?: [number, number];
  text?: string;
  language?: string;
}

export const attachments = signal<Attachment[]>([]);

export function attach(a: Attachment): void {
  attachments.update(list => [...list.filter(x => !(x.kind === a.kind && x.path === a.path && x.text === a.text)), a]);
}

export function detach(a: Attachment): void {
  attachments.update(list => list.filter(x => x !== a));
}

/** Saves a pasted image where Claude can read it. */
export async function uploadImage(blob: Blob): Promise<string> {
  const res = await fetch('/api/chat/attachment', { method: 'POST', body: blob, headers: { 'Content-Type': blob.type } });
  const body = await res.json();
  if (!res.ok) { throw new Error(body.error ?? 'The image could not be attached.'); }
  return body.path as string;
}

/** Where a chat image (a tool result's, or one sent) loads from. */
export function imageUrl(name: string): string {
  return `/api/chat/image?${new URLSearchParams({ name })}`;
}

/** The message as sent: the text, then what is attached, said so Claude reads it. Images go as images (sendMessage). */
export function composeMessage(text: string, attached: Attachment[]): string {
  if (!attached.length) { return text; }
  const parts = [text];
  const files = attached.filter(a => a.kind === 'file').map(a => a.path);
  if (files.length) { parts.push(`Attached (read these): ${files.join(', ')}`); }
  for (const a of attached.filter(x => x.kind === 'selection')) {
    const fence = a.text?.includes('```') ? '````' : '```';
    parts.push(`Selected in ${a.path}${a.lines ? ` (lines ${a.lines[0]}-${a.lines[1]})` : ''}:\n${fence}${a.language ?? ''}\n${a.text ?? ''}\n${fence}`);
  }
  return parts.join('\n\n');
}

export const items = signal<ChatItem[]>([]);
export const chatState = signal<ChatState | null>(null);
export const connected = signal(false);
export const activeChatId = signal<string>(loadJson('chat', { id: newChatId() }).id);

function newChatId(): string {
  return `chat-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

let socket: WebSocket | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let wanted: string | null = null;

function upsert(changes: ChatItem[]): void {
  items.update(list => {
    const next = [...list];
    for (const item of changes) {
      const at = next.findIndex(i => i.id === item.id);
      if (at >= 0) { next[at] = item; } else { next.push(item); }
    }
    return next;
  });
}

/** Opens a chat (its transcript streams in), reconnecting if the server restarts. */
export function openChat(id: string): void {
  wanted = id;
  activeChatId.set(id);
  saveJson('chat', { id });
  clearTimeout(retry);
  socket?.close();
  items.set([]);
  chatState.set(null);
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  const ws = new WebSocket(`${scheme}://${location.host}/api/chat?${new URLSearchParams({ id })}`);
  socket = ws;
  ws.onopen = () => connected.set(true);
  ws.onmessage = e => {
    const message = JSON.parse(String(e.data)) as { type: string; items?: ChatItem[]; state?: ChatState };
    if (message.type === 'snapshot') { items.set(message.items ?? []); chatState.set(message.state ?? null); }
    else if (message.type === 'items' && message.items) { upsert(message.items); }
    else if (message.type === 'state' && message.state) { chatState.set(message.state); }
    else if (message.type === 'removed' && typeof (message as { id?: unknown }).id === 'string') {
      const gone = (message as unknown as { id: string }).id;
      items.update(list => list.filter(i => i.id !== gone));
    }
  };
  ws.onclose = () => {
    if (socket !== ws) { return; }
    connected.set(false);
    socket = null;
    retry = setTimeout(() => { if (wanted === id) { openChat(id); } }, 2000);
  };
}

/** Opens the last chat the first time the panel shows. */
export function ensureChatOpen(): void {
  if (wanted === null) { openChat(activeChatId()); }
}

export function newChat(): void {
  openChat(newChatId());
}

/** The MCP servers the user keeps out of the chat (by name). */
export function disabledMcpServers(): string[] {
  return getSetting<string[]>('chat.disabledMcpServers') ?? [];
}

/** The options Claude Code is started with, from the settings. */
export function chatOptions() {
  // Servers switched off on the MCP Servers page: Code Designer's own are not started, and every one's tools are
  // kept out of the chat (mcp__<server> covers all of a server's tools).
  const off = disabledMcpServers();
  const mcpServers: Record<string, { command: string; args: string[] }> = {};
  for (const server of emulatorMcpServers(connectedEmulator())) {
    if (!off.includes(server.name)) { mcpServers[server.name] = { command: server.command, args: server.args }; }
  }
  return {
    cwd: workspaceFolder(),
    ...chosenAccount(),
    model: getSetting<string>('chat.claude.model'),
    effort: getSetting<string>('chat.claude.effort'),
    permissionMode: getSetting<string>('chat.claude.permissionMode'),
    agent: getSetting<string>('chat.claude.agent') || null,
    disallowedTools: [...(getSetting<string[]>('chat.disabledTools') ?? []), ...off.map(name => `mcp__${name}`)],
    claudePath: getSetting<string>('chat.claude.path') || null,
    mcpServers,
  };
}

function post(message: object): boolean {
  if (socket?.readyState !== WebSocket.OPEN) { return false; }
  socket.send(JSON.stringify(message));
  return true;
}

/** Sends a message (with images, the uploaded files' paths); while Claude works it waits in a queue. */
export function sendMessage(text: string, images: string[] = []): boolean {
  return post({ type: 'send', text, options: chatOptions(), images });
}

/** Takes back a message still waiting in the queue. */
export function unqueue(id: string): void { post({ type: 'unqueue', id }); }

/** Review of a turn's changed files: keep or undo one (or all, without a path). */
export function keepEdits(turn: number, path?: string): void { post({ type: 'keep', turn, path }); }
export function undoEdits(turn: number, path?: string): void { post({ type: 'undo', turn, path }); }
/** Puts every file Claude changed since a message back as it was before it. */
export function restoreTo(userItemId: string): void { post({ type: 'restore', id: userItemId }); }

/** A file's content before a turn changed it (null: Claude created the file). */
export async function originalContent(chatId: string, turn: number, path: string): Promise<string | null> {
  const res = await fetch(`/api/chat/original?${new URLSearchParams({ id: chatId, turn: String(turn), path })}`);
  const body = await res.json();
  if (!res.ok) { throw new Error(body.error ?? 'The earlier content is not known.'); }
  return body.original as string | null;
}

export function interrupt(): void {
  post({ type: 'interrupt' });
}

/**
 * Answers an approval. A question is answered with `answers` (question → chosen labels or written answer); an
 * approved plan can move the session to another permission `mode`; a denial can say what to do instead (`message`).
 */
export function answerPermission(id: string, decision: 'allow' | 'always' | 'deny', extra: { answers?: Record<string, string>; mode?: string; message?: string } = {}): void {
  post({ type: 'answer', id, decision, ...extra });
}

export async function listChats(): Promise<ChatSummary[]> {
  try { return await (await fetch('/api/chats')).json(); } catch { return []; }
}

export async function deleteChat(id: string): Promise<void> {
  await fetch(`/api/chats/delete?${new URLSearchParams({ id })}`, { method: 'POST' });
  if (id === activeChatId()) { newChat(); }
}
