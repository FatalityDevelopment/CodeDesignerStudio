// Chat sessions: each conversation is one Claude Code process in stream-json mode, launched with the user's own
// Claude Code login (or an Anthropic API key from the accounts screen). Messages go in on its stdin; its output
// becomes transcript items broadcast to the panels watching the chat; approvals it asks for over its control
// channel are shown in the panel and answered from there. Chats are saved in the user data folder, so they come
// back after a restart and continue with --resume.

import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { extname, join, resolve, sep } from 'node:path';
import type { WebSocket } from 'ws';
import { userDataDir } from '../files.ts';
import { anthropicKey } from './accounts.ts';
import { configDirFor } from './claudeAccounts.ts';
import { findClaudeCli } from './claudeCli.ts';
import { Transcript, type ChatItem } from './transcript.ts';
import { IMAGE_TYPES, storeImage } from './images.ts';
import { EDIT_TOOLS, EditTracker, editedPath } from './edits.ts';
import { parseContextUsage, parseUsage, type ContextUsage, type SessionUsage } from './usage.ts';

export interface McpServer { command: string; args: string[] }

export interface ChatOptions {
  cwd: string | null;
  auth: 'subscription' | 'apiKey';
  /** A model alias or name; 'default' leaves it to Claude Code. */
  model: string;
  effort: string;
  /** 'ask' asks before edits and commands; the others are Claude Code's permission modes. */
  permissionMode: 'ask' | 'acceptEdits' | 'auto' | 'plan';
  /** A Claude Code agent to run the conversation as (its name), or none. */
  agent: string | null;
  /** Tools Claude may not use in this chat (built-in or mcp__server__tool names). */
  disallowedTools: string[];
  claudePath: string | null;
  mcpServers: Record<string, McpServer>;
  /** Which Claude account (an added one's id; null for Claude Code's own), when auth is the subscription. */
  claudeAccount: string | null;
}

export const DEFAULT_OPTIONS: ChatOptions = {
  cwd: null, auth: 'subscription', model: 'default', effort: 'default', permissionMode: 'ask', agent: null, disallowedTools: [], claudePath: null, mcpServers: {}, claudeAccount: null,
};

const ID = /^[a-z0-9-]{8,64}$/;
const SNAPSHOT_HOOK = 'cds-snapshot';
const chatsDir = () => join(userDataDir(), 'chats');

export interface ChatSummary { id: string; title: string; updated: number }

interface Saved { id: string; title: string; created: number; updated: number; sessionId: string | null; items: ChatItem[]; account?: string | null }

/** The command-line arguments for a chat's Claude Code process. */
export function claudeArgs(options: ChatOptions, resume: string | null): string[] {
  const args = [
    '-p', '--input-format', 'stream-json', '--output-format', 'stream-json', '--verbose', '--include-partial-messages',
    // Approvals come to us over the control channel.
    '--permission-prompt-tool', 'stdio',
    // Hooks the user configured show in the chat as they run.
    '--include-hook-events',
  ];
  if (options.permissionMode !== 'ask') { args.push('--permission-mode', options.permissionMode); }
  if (options.model && options.model !== 'default') { args.push('--model', options.model); }
  if (options.effort && options.effort !== 'default') { args.push('--effort', options.effort); }
  if (options.agent) { args.push('--agent', options.agent); }
  if (options.disallowedTools.length) { args.push('--disallowedTools', ...options.disallowedTools); }
  if (Object.keys(options.mcpServers).length) { args.push('--mcp-config', JSON.stringify({ mcpServers: options.mcpServers })); }
  if (resume) { args.push('--resume', resume); }
  return args;
}

/** What an "Always allow" covers: a shell command exactly, any other tool by name. */
export function permissionKey(toolName: string, input: unknown): string {
  const command = (input as { command?: unknown } | null)?.command;
  return (toolName === 'Bash' || toolName === 'PowerShell') && typeof command === 'string' ? `${toolName}:${command}` : toolName;
}

export class ChatSession {
  readonly id: string;
  title: string;
  readonly created: number;
  updated: number;
  readonly transcript: Transcript;
  busy = false;
  private proc: ChildProcessWithoutNullStreams | null = null;
  private running: string | null = null;
  private readonly sockets = new Set<WebSocket>();
  private readonly alwaysAllow = new Set<string>();
  private stderr = '';
  private requestCounter = 0;
  /** Our control requests waiting for Claude Code's answer. */
  private readonly waiting = new Map<string, { resolve: (answer: Record<string, any>) => void; reject: (err: Error) => void; timer: ReturnType<typeof setTimeout> }>();
  readonly edits = new EditTracker();
  /** Messages sent while a turn ran, waiting for it to end (Claude Code's queued messages). */
  private readonly queue: Array<{ itemId: string; text: string; images: Array<{ mediaType: string; data: string }>; options: ChatOptions }> = [];
  private cwd: string | null = null;

  constructor(id: string, saved?: Saved) {
    this.id = id;
    this.title = saved?.title ?? 'New Chat';
    this.created = saved?.created ?? Date.now();
    this.updated = saved?.updated ?? this.created;
    this.transcript = new Transcript(saved?.items ?? [], storeImage);
    this.transcript.sessionId = saved?.sessionId ?? null;
    this.account = saved?.account ?? null;
  }

  /** The account the Claude Code session belongs to (its transcript lives in that account's folder). */
  private account: string | null = null;

  attach(socket: WebSocket): void {
    this.sockets.add(socket);
    socket.send(JSON.stringify({ type: 'snapshot', state: this.state(), items: this.transcript.items }));
    socket.on('close', () => this.sockets.delete(socket));
  }

  private state() {
    return { id: this.id, title: this.title, busy: this.busy, model: this.transcript.model, mcpServers: this.transcript.mcpServers, tools: this.transcript.tools };
  }

  private broadcast(message: object): void {
    const text = JSON.stringify(message);
    for (const s of this.sockets) { if (s.readyState === s.OPEN) { s.send(text); } }
  }

  private emit(items: ChatItem[]): void {
    if (items.length) { this.broadcast({ type: 'items', items }); }
  }

  private setBusy(busy: boolean): void {
    this.busy = busy;
    this.broadcast({ type: 'state', state: this.state() });
  }

  private notice(level: 'info' | 'error', text: string): void {
    this.emit([this.transcript.upsert({ kind: 'notice', id: this.transcript.nextId('notice'), level, text })]);
  }

  private write(message: object): void {
    this.proc?.stdin.write(`${JSON.stringify(message)}\n`);
  }

  /** Starts Claude Code for these options (again, if they changed), resuming the conversation. */
  private async start(options: ChatOptions): Promise<boolean> {
    const fingerprint = JSON.stringify(options);
    if (this.proc && this.running === fingerprint) { return true; }
    this.stop();
    const path = findClaudeCli(options.claudePath);
    if (!path) {
      this.notice('error', 'Claude Code is not installed (or not where the chat.claude.path setting says). Install it, then sign in from Accounts.');
      return false;
    }
    const env: NodeJS.ProcessEnv = { ...process.env, CLAUDE_CODE_ENTRYPOINT: 'code-designer' };
    if (options.auth === 'apiKey') {
      const key = await anthropicKey();
      if (!key) { this.notice('error', 'No Anthropic API key is set. Add one in Accounts, or switch the chat to your Claude subscription.'); return false; }
      env.ANTHROPIC_API_KEY = key;
    } else {
      // The subscription login is used only when no key is in the environment.
      delete env.ANTHROPIC_API_KEY;
      delete env.ANTHROPIC_AUTH_TOKEN;
    }
    const dir = options.auth === 'subscription' ? await configDirFor(options.claudeAccount) : undefined;
    if (dir) { env.CLAUDE_CONFIG_DIR = dir; }
    // Claude Code keeps a conversation in its configuration folder: in another folder (another account) it starts
    // afresh. The API key and the default account share Claude Code's own folder.
    const account = dir ? options.claudeAccount : null;
    if (this.transcript.sessionId && account !== this.account) {
      this.transcript.sessionId = null;
      this.notice('info', 'This chat now runs on another account: Claude starts a new conversation and does not see the messages above.');
    }
    this.account = account;
    const cwd = options.cwd && existsSync(options.cwd) ? options.cwd : process.env.USERPROFILE ?? process.env.HOME ?? '.';
    this.cwd = cwd;
    let proc: ChildProcessWithoutNullStreams;
    try {
      proc = spawn(path, claudeArgs(options, this.transcript.sessionId), { cwd, env, windowsHide: true });
    } catch (err) {
      this.notice('error', `Claude Code could not start: ${(err as Error).message}`);
      return false;
    }
    this.proc = proc;
    this.running = fingerprint;
    this.stderr = '';
    let buffer = '';
    proc.stdout.setEncoding('utf8');
    proc.stdout.on('data', (chunk: string) => {
      buffer += chunk;
      let nl: number;
      while ((nl = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, nl).trim();
        buffer = buffer.slice(nl + 1);
        if (!line) { continue; }
        try { this.handle(JSON.parse(line)); } catch { /* not JSON: ignore */ }
      }
    });
    proc.stderr.setEncoding('utf8');
    proc.stderr.on('data', (chunk: string) => { this.stderr = (this.stderr + chunk).slice(-4000); });
    proc.on('error', err => this.notice('error', `Claude Code could not start: ${err.message}`));
    proc.on('exit', code => {
      if (this.proc !== proc) { return; }
      this.proc = null;
      for (const w of this.waiting.values()) { clearTimeout(w.timer); w.reject(new Error('Claude Code stopped')); }
      this.waiting.clear();
      this.running = null;
      if (this.busy) {
        const detail = this.stderr.trim().split('\n').slice(-3).join('\n');
        this.notice('error', `Claude Code stopped (exit code ${code}).${detail ? `\n${detail}` : ''}`);
        this.setBusy(false);
        // Messages waiting for the turn go now (Claude Code starts again for them).
        const next = this.queue.shift();
        if (next) { void this.deliver(next); }
      }
    });
    // A PreToolUse hook on file edits saves each file before Claude changes it, for review and checkpoints.
    this.write({
      type: 'control_request', request_id: this.requestId(),
      request: { subtype: 'initialize', hooks: { PreToolUse: [{ matcher: [...EDIT_TOOLS].join('|'), hookCallbackIds: [SNAPSHOT_HOOK] }] } },
    });
    return true;
  }

  private requestId(): string {
    return `cds-${(this.requestCounter++).toString(36)}`;
  }

  private handle(line: Record<string, any>): void {
    if (line.type === 'control_request') { this.controlRequest(line.request_id, line.request ?? {}); return; }
    if (line.type === 'control_response') { this.answered(line.response ?? {}); return; }
    if (line.type === 'control_cancel_request') { return; }
    const changed = this.transcript.ingest(line);
    this.emit(changed);
    // Failing a hook callback, the edit is noticed in the stream, before Claude Code runs the tool.
    for (const item of changed) {
      if (item.kind !== 'tool' || !EDIT_TOOLS.has(item.name)) { continue; }
      const path = editedPath(item.name, item.input, this.cwd);
      if (path && item.status === 'running') { void this.edits.snapshot(path); }
      // The card lists a file once an edit to it has run (not when it was only snapshotted: it may be denied).
      if (path && item.status === 'done' && this.edits.applied(path)) { this.emitEdits(this.edits.turns.length - 1); }
    }
    if (line.type === 'system' && line.subtype === 'init') { this.broadcast({ type: 'state', state: this.state() }); }
    if (line.type === 'result') {
      this.updated = Date.now();
      this.setBusy(false);
      void this.save();
      const next = this.queue.shift();
      if (next) { void this.deliver(next); }
    }
  }

  private answered(response: Record<string, any>): void {
    const w = this.waiting.get(response.request_id);
    if (!w) { return; }
    this.waiting.delete(response.request_id);
    clearTimeout(w.timer);
    if (response.subtype === 'error') { w.reject(new Error(String(response.error ?? 'Claude Code refused the request'))); }
    else { w.resolve(response.response ?? {}); }
  }

  /** Asks the running Claude Code something over the control channel. */
  private query(request: Record<string, unknown>, timeoutMs = 30_000): Promise<Record<string, any>> {
    if (!this.proc) { return Promise.reject(new Error('Claude Code is not running')); }
    const id = this.requestId();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.waiting.delete(id); reject(new Error('Claude Code did not answer')); }, timeoutMs);
      this.waiting.set(id, { resolve, reject, timer });
      this.write({ type: 'control_request', request_id: id, request });
    });
  }

  /**
   * What fills this chat's context and what the session has used, as /context and /usage show them. Starts
   * Claude Code for the chat (resuming it) when it is not running; a running turn is asked as it is.
   */
  async usage(options: ChatOptions): Promise<{ context: ContextUsage; usage: SessionUsage }> {
    if (!this.proc || (!this.busy && this.running !== JSON.stringify(options))) {
      if (!(await this.start(options))) { throw new Error('Claude Code could not start'); }
    }
    const [context, usage] = await Promise.all([
      this.query({ subtype: 'get_context_usage', detail: 'full' }),
      this.query({ subtype: 'get_usage', skip_behaviors: true }),
    ]);
    return { context: parseContextUsage(context), usage: parseUsage(usage) };
  }

  private respond(requestId: string, response: object): void {
    this.write({ type: 'control_response', response: { subtype: 'success', request_id: requestId, response } });
  }

  private controlRequest(requestId: string, request: Record<string, any>): void {
    if (request.subtype === 'hook_callback') { void this.hookCallback(requestId, request); return; }
    if (request.subtype !== 'can_use_tool') {
      this.write({ type: 'control_response', response: { subtype: 'error', request_id: requestId, error: `Unsupported request: ${request.subtype}` } });
      return;
    }
    const toolName = String(request.tool_name ?? 'tool');
    const input = request.input ?? {};
    if (this.alwaysAllow.has(permissionKey(toolName, input))) {
      this.respond(requestId, { behavior: 'allow', updatedInput: input });
      return;
    }
    this.emit([this.transcript.upsert({ kind: 'permission', id: requestId, toolName, input, status: 'pending' })]);
  }

  private async hookCallback(requestId: string, request: Record<string, any>): Promise<void> {
    try {
      if (request.callback_id === SNAPSHOT_HOOK) {
        const input = request.input ?? {};
        const path = editedPath(String(input.tool_name ?? ''), input.tool_input, this.cwd);
        if (path) { await this.edits.snapshot(path); }
      }
    } finally {
      // An empty answer lets the tool run.
      this.respond(requestId, {});
    }
  }

  /** The changed-files card of a turn. */
  emitEdits(turn: number): void {
    const t = this.edits.turns[turn];
    if (!t || !t.files.size) { return; }
    this.emit([this.transcript.upsert({ kind: 'edits', id: `edits:${t.userItemId}`, turn, userItemId: t.userItemId, files: this.edits.summary(turn) })]);
  }

  async keep(turn: number, path: string | null): Promise<void> {
    for (const f of this.edits.summary(turn)) { if (!path || f.path === path) { this.edits.keep(turn, f.path); } }
    this.emitEdits(turn);
  }

  async undo(turn: number, path: string | null): Promise<void> {
    for (const f of this.edits.summary(turn)) { if ((!path || f.path === path) && f.status !== 'undone') { await this.edits.undo(turn, f.path); } }
    this.emitEdits(turn);
  }

  /** Restores the files to before a message: every change since, in any turn. */
  async restore(userItemId: string): Promise<void> {
    const restored = await this.edits.restoreTo(userItemId);
    this.edits.turns.forEach((_, i) => this.emitEdits(i));
    this.notice('info', restored.length ? `Restored ${restored.length} file${restored.length === 1 ? '' : 's'} to before that message.` : 'No files had changed since that message.');
  }

  /** The content a file had before a turn changed it, for the diff (undefined: not known here). */
  original(turn: number, path: string): string | null | undefined {
    return this.edits.find(turn, path)?.original;
  }

  /**
   * The user's answer to an approval request. A question (AskUserQuestion) is answered with `answers` (question →
   * the chosen labels, or what the user wrote); an approved plan (ExitPlanMode) may move the session to `mode`; a
   * denial may say why (`message`: what to do instead).
   */
  answer(requestId: string, decision: 'allow' | 'always' | 'deny', extra: { answers?: Record<string, string>; mode?: string; message?: string } = {}): void {
    const item = this.transcript.get(requestId);
    if (item?.kind !== 'permission' || item.status !== 'pending') { return; }
    if (decision === 'deny') {
      const message = extra.message?.trim()
        ? `The user declined this and said: ${extra.message.trim()}`
        : item.toolName === 'ExitPlanMode' ? 'The user wants to keep planning. Ask what to change, or refine the plan.' : 'The user declined this action.';
      this.respond(requestId, { behavior: 'deny', message });
    } else {
      if (decision === 'always') { this.alwaysAllow.add(permissionKey(item.toolName, item.input)); }
      const input = item.toolName === 'AskUserQuestion' && extra.answers
        ? { ...(item.input as object), answers: extra.answers }
        : item.input;
      const modes = ['default', 'acceptEdits', 'auto', 'bypassPermissions'];
      this.respond(requestId, {
        behavior: 'allow', updatedInput: input,
        ...(item.toolName === 'ExitPlanMode' && extra.mode && modes.includes(extra.mode)
          ? { updatedPermissions: [{ type: 'setMode', mode: extra.mode, destination: 'session' }] } : {}),
      });
    }
    this.emit([this.transcript.upsert({
      ...item, status: decision === 'deny' ? 'denied' : 'allowed',
      ...(extra.answers ? { answers: extra.answers } : {}),
    })]);
  }

  /**
   * Sends a message, with images (files the panel uploaded) sent as images, as Claude Code sends pasted ones. While a
   * turn runs the message waits in a queue and goes when it ends.
   */
  async send(text: string, options: ChatOptions, imagePaths: string[] = []): Promise<void> {
    if (this.title === 'New Chat') {
      this.title = text.replace(/\s+/g, ' ').trim().slice(0, 60) || 'New Chat';
    }
    const images = await readAttachments(imagePaths);
    const names = images.map(i => storeImage(i.mediaType, i.data)).filter((n): n is string => !!n);
    const queued = this.busy || this.queue.length > 0;
    const userItem = this.transcript.upsert({
      kind: 'user', id: this.transcript.nextId('user'), text, ...(names.length ? { images: names } : {}), ...(queued ? { queued: true } : {}),
    });
    this.emit([userItem]);
    const message = { itemId: userItem.id, text, images, options };
    if (queued) { this.queue.push(message); return; }
    await this.deliver(message);
  }

  /** Withdraws a message still waiting in the queue. */
  unqueue(itemId: string): void {
    const i = this.queue.findIndex(m => m.itemId === itemId);
    if (i < 0) { return; }
    this.queue.splice(i, 1);
    const item = this.transcript.get(itemId);
    if (item?.kind === 'user') {
      this.transcript.items.splice(this.transcript.items.indexOf(item), 1);
      this.broadcast({ type: 'removed', id: itemId });
      // The transcript's index is rebuilt from its items.
      this.transcript.reindex();
    }
  }

  private async deliver(message: { itemId: string; text: string; images: Array<{ mediaType: string; data: string }>; options: ChatOptions }): Promise<void> {
    const item = this.transcript.get(message.itemId);
    if (item?.kind === 'user' && item.queued) {
      // A queued message moves to where it is sent: after the turn it waited for.
      const { queued: _, ...rest } = item;
      this.transcript.items.splice(this.transcript.items.indexOf(item), 1);
      this.transcript.reindex();
      this.broadcast({ type: 'removed', id: item.id });
      this.emit([this.transcript.upsert(rest)]);
    }
    this.edits.startTurn(message.itemId);
    this.setBusy(true);
    if (!(await this.start(message.options))) { this.setBusy(false); void this.save(); return; }
    const content = message.images.length
      ? [{ type: 'text', text: message.text }, ...message.images.map(i => ({ type: 'image', source: { type: 'base64', media_type: i.mediaType, data: i.data } }))]
      : message.text;
    this.write({ type: 'user', message: { role: 'user', content }, parent_tool_use_id: null, session_id: this.transcript.sessionId ?? '' });
  }

  interrupt(): void {
    if (this.proc && this.busy) { this.write({ type: 'control_request', request_id: this.requestId(), request: { subtype: 'interrupt' } }); }
  }

  stop(): void {
    const proc = this.proc;
    this.proc = null;
    this.running = null;
    if (proc) { proc.stdin.end(); proc.kill(); }
    for (const w of this.waiting.values()) { clearTimeout(w.timer); w.reject(new Error('Claude Code stopped')); }
    this.waiting.clear();
  }

  async save(): Promise<void> {
    if (!this.transcript.items.length) { return; }
    await mkdir(chatsDir(), { recursive: true });
    const saved: Saved = {
      id: this.id, title: this.title, created: this.created, updated: this.updated,
      sessionId: this.transcript.sessionId, items: this.transcript.items, account: this.account,
    };
    await writeFile(join(chatsDir(), `${this.id}.json`), JSON.stringify(saved));
  }
}

/** The pasted images the panel uploaded (only files in the attachments folder), as base64 for the message. */
async function readAttachments(paths: string[]): Promise<Array<{ mediaType: string; data: string }>> {
  const dir = resolve(userDataDir(), 'attachments');
  const out: Array<{ mediaType: string; data: string }> = [];
  for (const p of paths.slice(0, 20)) {
    const full = resolve(p);
    if (!full.startsWith(dir + sep)) { continue; }
    const mediaType = Object.entries(IMAGE_TYPES).find(([, ext]) => `.${ext}` === extname(full).toLowerCase())?.[0];
    if (!mediaType) { continue; }
    try { out.push({ mediaType, data: (await readFile(full)).toString('base64') }); } catch { /* gone: skipped */ }
  }
  return out;
}

const sessions = new Map<string, ChatSession>();

export function isChatId(id: string | null): id is string {
  return !!id && ID.test(id);
}

export async function chatSession(id: string): Promise<ChatSession> {
  let session = sessions.get(id);
  if (!session) {
    let saved: Saved | undefined;
    try { saved = JSON.parse(await readFile(join(chatsDir(), `${id}.json`), 'utf8')) as Saved; } catch { /* a new chat */ }
    session = sessions.get(id) ?? new ChatSession(id, saved);
    sessions.set(id, session);
  }
  return session;
}

export async function listChats(): Promise<ChatSummary[]> {
  const byId = new Map<string, ChatSummary>();
  try {
    for (const name of await readdir(chatsDir())) {
      if (!name.endsWith('.json')) { continue; }
      try {
        const saved = JSON.parse(await readFile(join(chatsDir(), name), 'utf8')) as Saved;
        byId.set(saved.id, { id: saved.id, title: saved.title, updated: saved.updated });
      } catch { /* unreadable: skipped */ }
    }
  } catch { /* no chats yet */ }
  for (const s of sessions.values()) {
    if (s.transcript.items.length) { byId.set(s.id, { id: s.id, title: s.title, updated: s.updated }); }
  }
  return [...byId.values()].sort((a, b) => b.updated - a.updated);
}

export async function deleteChat(id: string): Promise<void> {
  sessions.get(id)?.stop();
  sessions.delete(id);
  await rm(join(chatsDir(), `${id}.json`), { force: true });
}

/** The studio MCP server (mcp/studio.ts), which every chat gets once the server knows its port. */
let studioServer: McpServer | null = null;

export function setStudioServer(server: McpServer | null): void {
  studioServer = server;
}

/** The studio MCP server every chat gets, or null before the server knows its port. */
export function studioMcpServer(): McpServer | null {
  return studioServer;
}

/** Parses and checks the options a panel sends with a message. */
export function parseOptions(raw: unknown): ChatOptions {
  const o = (raw ?? {}) as Partial<ChatOptions>;
  // Model names may carry a context suffix: claude-fable-5-2[1m].
  const text = (v: unknown, fallback: string) => (typeof v === 'string' && /^[\w.:-]{1,64}(\[\w+\])?$/.test(v) ? v : fallback);
  const mcpServers: Record<string, McpServer> = {};
  for (const [name, server] of Object.entries(o.mcpServers ?? {})) {
    if (/^[\w-]{1,32}$/.test(name) && typeof server?.command === 'string' && Array.isArray(server.args) && server.args.every(a => typeof a === 'string')) {
      mcpServers[name] = { command: server.command, args: server.args };
    }
  }
  const disallowedTools = Array.isArray(o.disallowedTools) ? o.disallowedTools.filter((t): t is string => typeof t === 'string' && /^[\w.:*()-]{1,128}$/.test(t)) : [];
  // The studio server unless the user switched it off (its tools disallowed as a whole).
  if (studioServer && !disallowedTools.includes('mcp__studio')) { mcpServers.studio = studioServer; }
  return {
    cwd: typeof o.cwd === 'string' ? o.cwd : null,
    auth: o.auth === 'apiKey' ? 'apiKey' : 'subscription',
    model: text(o.model, 'default'),
    effort: text(o.effort, 'default'),
    permissionMode: (['ask', 'acceptEdits', 'auto', 'plan'] as const).includes(o.permissionMode as never) ? o.permissionMode! : 'ask',
    agent: typeof o.agent === 'string' && /^[\w-]{1,64}$/.test(o.agent) ? o.agent : null,
    disallowedTools,
    claudePath: typeof o.claudePath === 'string' && o.claudePath ? o.claudePath : null,
    mcpServers,
    claudeAccount: typeof o.claudeAccount === 'string' && /^[a-f0-9]{8}$/.test(o.claudeAccount) ? o.claudeAccount : null,
  };
}
