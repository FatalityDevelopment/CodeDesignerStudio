// The chat's client side: which chat is open, its items as the server streams them (server/src/chat), and the
// actions the panel takes (send, stop, answer an approval, new chat, switch chat). The options sent with each
// message come from the settings (chat.*), so the accounts screen and the Settings editor drive them.

import { signal } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { getSetting } from '../../platform/configuration';
import { workspaceFolder } from '../files/workspace';

/** As server/src/chat/transcript.ts defines them. */
export type ChatItem =
  | { kind: 'user'; id: string; text: string }
  | { kind: 'text'; id: string; text: string; parent: string | null }
  | { kind: 'thinking'; id: string; text: string; parent: string | null }
  | { kind: 'tool'; id: string; name: string; input: unknown; status: 'running' | 'done' | 'error'; result?: string; parent: string | null }
  | { kind: 'permission'; id: string; toolName: string; input: unknown; status: 'pending' | 'allowed' | 'denied' }
  | { kind: 'result'; id: string; isError: boolean; text?: string; costUsd?: number; durationMs?: number; turns?: number }
  | { kind: 'notice'; id: string; level: 'info' | 'error'; text: string };

export interface ChatSummary { id: string; title: string; updated: number }
export interface ChatState { id: string; title: string; busy: boolean; model: string | null; mcpServers?: Array<{ name: string; status: string }> }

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

/** The options Claude Code is started with, from the settings. */
export function chatOptions() {
  const ps2 = getSetting<string>('ps2Emulator.path');
  const mcpServers: Record<string, { command: string; args: string[] }> = {};
  if (ps2 && getSetting<boolean>('chat.ps2EmulatorTools')) {
    mcpServers.ps2emulator = { command: ps2, args: ['mcp', '--attach', getSetting<string>('ps2Emulator.debugServer')] };
  }
  return {
    cwd: workspaceFolder(),
    auth: getSetting<string>('chat.claude.account'),
    model: getSetting<string>('chat.claude.model'),
    effort: getSetting<string>('chat.claude.effort'),
    permissionMode: getSetting<string>('chat.claude.permissionMode'),
    agent: getSetting<string>('chat.claude.agent') || null,
    claudePath: getSetting<string>('chat.claude.path') || null,
    mcpServers,
  };
}

function post(message: object): boolean {
  if (socket?.readyState !== WebSocket.OPEN) { return false; }
  socket.send(JSON.stringify(message));
  return true;
}

export function sendMessage(text: string): boolean {
  return post({ type: 'send', text, options: chatOptions() });
}

export function interrupt(): void {
  post({ type: 'interrupt' });
}

export function answerPermission(id: string, decision: 'allow' | 'always' | 'deny'): void {
  post({ type: 'answer', id, decision });
}

export async function listChats(): Promise<ChatSummary[]> {
  try { return await (await fetch('/api/chats')).json(); } catch { return []; }
}

export async function deleteChat(id: string): Promise<void> {
  await fetch(`/api/chats/delete?${new URLSearchParams({ id })}`, { method: 'POST' });
  if (id === activeChatId()) { newChat(); }
}
