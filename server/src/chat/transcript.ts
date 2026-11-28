// A chat's transcript, built from Claude Code's stream-json output (`claude -p --output-format stream-json
// --include-partial-messages`). Each line the CLI prints becomes changes to a list of chat items: the user's
// messages, Claude's text (streamed as it is written), tool calls with their results, approval requests and the
// end-of-turn summary. Items have ids, so the panel applies changes as upserts.

export type ChatItem =
  | { kind: 'user'; id: string; text: string }
  | { kind: 'text'; id: string; text: string; parent: string | null }
  | { kind: 'thinking'; id: string; text: string; parent: string | null }
  | {
    kind: 'tool'; id: string; name: string; input: unknown; status: 'running' | 'done' | 'error';
    result?: string; parent: string | null;
  }
  | { kind: 'permission'; id: string; toolName: string; input: unknown; status: 'pending' | 'allowed' | 'denied' }
  | {
    kind: 'result'; id: string; isError: boolean; text?: string; costUsd?: number; durationMs?: number; turns?: number;
    inputTokens?: number; outputTokens?: number;
  }
  | { kind: 'hook'; id: string; event: string; name: string; status: 'running' | 'done' | 'error'; output?: string }
  | {
    kind: 'edits'; id: string; turn: number; userItemId: string;
    files: Array<{ path: string; status: 'changed' | 'kept' | 'undone'; created: boolean }>;
  }
  | { kind: 'notice'; id: string; level: 'info' | 'error'; text: string };

/** Tool results are cut to this length for the panel (the CLI keeps the whole thing). */
export const MAX_RESULT_CHARS = 20_000;

type Json = Record<string, any>;

function resultText(content: unknown): string {
  if (typeof content === 'string') { return content; }
  if (Array.isArray(content)) {
    return content.map(c => (c?.type === 'text' ? c.text : c?.type === 'image' ? '[image]' : '')).filter(Boolean).join('\n');
  }
  return content === undefined || content === null ? '' : JSON.stringify(content);
}

function clip(text: string): string {
  return text.length > MAX_RESULT_CHARS ? `${text.slice(0, MAX_RESULT_CHARS)}\n… (${text.length - MAX_RESULT_CHARS} more characters)` : text;
}

function tokens(usage: unknown, keys: string[]): number | undefined {
  if (!usage || typeof usage !== 'object') { return undefined; }
  const u = usage as Record<string, unknown>;
  const values = keys.map(k => u[k]).filter((v): v is number => typeof v === 'number');
  return values.length ? values.reduce((a, b) => a + b, 0) : undefined;
}

/**
 * A hook's lifecycle event (--include-hook-events) as a chat item. Claude Code's own and the app's callback hooks
 * are left out; shown are the user's hooks, while running and with what they printed.
 */
function hookItem(line: Json, previous: ChatItem | undefined): ChatItem | null {
  const name = String(line.hook_name ?? line.command ?? line.name ?? '');
  if (/callback|cds-/i.test(name) || line.hook_type === 'callback') { return null; }
  const event = String(line.hook_event ?? line.hook_event_name ?? line.event ?? (previous?.kind === 'hook' ? previous.event : 'hook'));
  const id = String(line.hook_id ?? `${event}:${name}`);
  const output = [line.output, line.stdout, line.stderr].filter(v => typeof v === 'string' && v.trim()).join('\n') || (previous?.kind === 'hook' ? previous.output : undefined);
  const failed = (typeof line.exit_code === 'number' && line.exit_code !== 0) || line.outcome === 'error' || line.outcome === 'blocked';
  const status = line.subtype === 'hook_response' ? (failed ? 'error' : 'done') : 'running';
  return { kind: 'hook', id: `hook:${id}`, event, name: name || event, status, ...(output ? { output: clip(output) } : {}) };
}

export class Transcript {
  readonly items: ChatItem[] = [];
  private readonly at = new Map<string, number>();
  /** Claude Code's session id (from its init message), for --resume. */
  sessionId: string | null = null;
  model: string | null = null;
  /** The MCP servers Claude Code connected to, as its init message reports them. */
  mcpServers: Array<{ name: string; status: string }> = [];
  /** The tools Claude Code offers in this chat (built-in and MCP), from its init message. */
  tools: string[] = [];
  private currentMessage = new Map<string | null, string>();
  private streamed = new Set<string>();
  private counter = 0;

  constructor(items: ChatItem[] = []) {
    for (const item of items) { this.upsert(item); }
  }

  get(id: string): ChatItem | undefined {
    const i = this.at.get(id);
    return i === undefined ? undefined : this.items[i];
  }

  /** Adds or replaces an item by id; returns it. */
  upsert(item: ChatItem): ChatItem {
    const i = this.at.get(item.id);
    if (i === undefined) { this.at.set(item.id, this.items.length); this.items.push(item); }
    else { this.items[i] = item; }
    return item;
  }

  nextId(prefix: string): string {
    return `${prefix}-${Date.now().toString(36)}-${(this.counter++).toString(36)}`;
  }

  /** One line of CLI output; returns the items it changed. Control requests are the session's business. */
  ingest(line: Json): ChatItem[] {
    const changed: ChatItem[] = [];
    const parent: string | null = line.parent_tool_use_id ?? null;
    switch (line.type) {
      case 'system':
        if (line.subtype === 'init') {
          this.sessionId = line.session_id ?? this.sessionId;
          this.model = line.model ?? this.model;
          if (Array.isArray(line.tools)) { this.tools = line.tools.filter((t: unknown) => typeof t === 'string'); }
          if (Array.isArray(line.mcp_servers)) {
            this.mcpServers = line.mcp_servers.filter((s: any) => typeof s?.name === 'string').map((s: any) => ({ name: s.name, status: String(s.status ?? 'unknown') }));
          }
        } else if (typeof line.subtype === 'string' && line.subtype.startsWith('hook_')) {
          const hook = hookItem(line, this.get(String(line.hook_id ?? '')));
          if (hook) { changed.push(this.upsert(hook)); }
        } else if (line.subtype === 'api_retry') {
          changed.push(this.upsert({ kind: 'notice', id: this.nextId('retry'), level: 'info', text: `The API is busy; retrying (attempt ${line.attempt ?? '?'}).` }));
        }
        break;
      case 'stream_event': {
        const e = line.event as Json | undefined;
        if (!e) { break; }
        if (e.type === 'message_start') {
          const id = e.message?.id as string | undefined;
          if (id) { this.currentMessage.set(parent, id); this.streamed.add(id); }
        } else if (e.type === 'content_block_start' || e.type === 'content_block_delta') {
          const msg = this.currentMessage.get(parent);
          if (!msg) { break; }
          const key = `${msg}:${e.index}`;
          const block = e.content_block as Json | undefined;
          if (block?.type === 'text') {
            changed.push(this.upsert({ kind: 'text', id: key, text: block.text ?? '', parent }));
          } else if (block?.type === 'thinking') {
            changed.push(this.upsert({ kind: 'thinking', id: key, text: block.thinking ?? '', parent }));
          } else if (block?.type === 'tool_use') {
            changed.push(this.upsert({ kind: 'tool', id: block.id, name: block.name, input: {}, status: 'running', parent }));
          } else if (e.delta?.type === 'text_delta') {
            const item = this.get(key);
            const text = (item?.kind === 'text' ? item.text : '') + (e.delta.text ?? '');
            changed.push(this.upsert({ kind: 'text', id: key, text, parent }));
          } else if (e.delta?.type === 'thinking_delta') {
            const item = this.get(key);
            const text = (item?.kind === 'thinking' ? item.text : '') + (e.delta.thinking ?? '');
            changed.push(this.upsert({ kind: 'thinking', id: key, text, parent }));
          }
        }
        break;
      }
      case 'assistant': {
        const message = line.message as Json | undefined;
        const blocks: Json[] = Array.isArray(message?.content) ? message!.content : [];
        const wasStreamed = message?.id && this.streamed.has(message.id);
        blocks.forEach((block, i) => {
          if (block.type === 'tool_use') {
            const existing = this.get(block.id);
            const status = existing?.kind === 'tool' ? existing.status : 'running';
            const result = existing?.kind === 'tool' ? existing.result : undefined;
            changed.push(this.upsert({ kind: 'tool', id: block.id, name: block.name, input: block.input ?? {}, status, result, parent }));
          } else if (block.type === 'text' && !wasStreamed && block.text) {
            // Without partial messages (or a subagent's forwarded text), the whole text arrives here.
            changed.push(this.upsert({ kind: 'text', id: `${message?.id ?? this.nextId('msg')}:t${i}`, text: block.text, parent }));
          }
        });
        break;
      }
      case 'user': {
        const blocks: Json[] = Array.isArray(line.message?.content) ? line.message.content : [];
        for (const block of blocks) {
          if (block.type !== 'tool_result') { continue; }
          const tool = this.get(block.tool_use_id);
          if (tool?.kind !== 'tool') { continue; }
          changed.push(this.upsert({ ...tool, status: block.is_error ? 'error' : 'done', result: clip(resultText(block.content)) }));
        }
        break;
      }
      case 'result':
        this.sessionId = line.session_id ?? this.sessionId;
        // A tool still running when the turn ends was interrupted.
        for (const item of this.items) {
          if (item.kind === 'tool' && item.status === 'running') { changed.push(this.upsert({ ...item, status: 'error', result: item.result ?? 'Stopped.' })); }
          if (item.kind === 'permission' && item.status === 'pending') { changed.push(this.upsert({ ...item, status: 'denied' })); }
        }
        changed.push(this.upsert({
          kind: 'result', id: this.nextId('result'), isError: !!line.is_error,
          text: line.is_error ? (typeof line.result === 'string' ? line.result : line.subtype) : undefined,
          costUsd: typeof line.total_cost_usd === 'number' ? line.total_cost_usd : undefined,
          durationMs: line.duration_ms, turns: line.num_turns,
          inputTokens: tokens(line.usage, ['input_tokens', 'cache_read_input_tokens', 'cache_creation_input_tokens']),
          outputTokens: tokens(line.usage, ['output_tokens']),
        }));
        break;
    }
    return changed;
  }
}
