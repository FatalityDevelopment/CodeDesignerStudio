// Token usage as Claude Code reports it over its control channel:
//   get_context_usage  what fills the context window (system prompt, tools, each MCP server's tools, loaded or
//                      deferred, memory files, skills, the conversation) — what /context shows;
//   get_usage          the session's cost and tokens per model, and the claude.ai plan's rate limits — /usage.
// The answers are large (get_context_usage includes the grid /context draws); these keep what the panel shows.

type Json = Record<string, any>;

export interface ContextUsage {
  model: string | null;
  totalTokens: number;
  maxTokens: number;
  percentage: number;
  autoCompactThreshold: number | null;
  categories: Array<{ name: string; tokens: number; kind: string }>;
  mcpServers: Array<{ name: string; tokens: number; loadedTokens: number; tools: Array<{ name: string; tokens: number; loaded: boolean }> }>;
  memoryFiles: Array<{ path: string; tokens: number }>;
  skills: Array<{ name: string; tokens: number }>;
  messages: { toolCalls: number; toolResults: number; assistant: number; user: number; attachments: number; byTool: Array<{ name: string; callTokens: number; resultTokens: number }> } | null;
}

export interface RateLimit { label: string; percent: number; resetsAt: string | null; severity: string; active: boolean }

export interface SessionUsage {
  costUsd: number;
  apiMs: number;
  linesAdded: number;
  linesRemoved: number;
  models: Array<{ model: string; inputTokens: number; cacheReadTokens: number; cacheWriteTokens: number; outputTokens: number; costUsd: number }>;
  subscription: string | null;
  rateLimits: RateLimit[];
}

const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
const str = (v: unknown): string => (typeof v === 'string' ? v : '');
const list = (v: unknown): Json[] => (Array.isArray(v) ? v.filter(x => x && typeof x === 'object') : []);

export function parseContextUsage(a: Json): ContextUsage {
  const servers = new Map<string, ContextUsage['mcpServers'][number]>();
  for (const t of list(a.mcpTools)) {
    const name = str(t.serverName) || 'unknown';
    const server = servers.get(name) ?? { name, tokens: 0, loadedTokens: 0, tools: [] };
    const loaded = t.isLoaded !== false;
    const tokens = num(t.tokens);
    const toolName = str(t.name);
    server.tools.push({ name: toolName.startsWith(`mcp__${name}__`) ? toolName.slice(name.length + 7) : toolName, tokens, loaded });
    server.tokens += tokens;
    if (loaded) { server.loadedTokens += tokens; }
    servers.set(name, server);
  }
  for (const s of servers.values()) { s.tools.sort((x, y) => y.tokens - x.tokens); }
  const m = a.messageBreakdown && typeof a.messageBreakdown === 'object' ? a.messageBreakdown as Json : null;
  return {
    model: str(a.model) || null,
    totalTokens: num(a.totalTokens),
    maxTokens: num(a.maxTokens),
    percentage: num(a.percentage),
    autoCompactThreshold: a.isAutoCompactEnabled === false ? null : (num(a.autoCompactThreshold) || null),
    categories: list(a.categories).map(c => ({ name: str(c.name), tokens: num(c.tokens), kind: str(c.kind) || (c.isDeferred ? 'deferred' : 'used') })),
    mcpServers: [...servers.values()].sort((x, y) => y.tokens - x.tokens),
    memoryFiles: list(a.memoryFiles).map(f => ({ path: str(f.path), tokens: num(f.tokens) })),
    skills: list(a.skills?.skillFrontmatter).map(s => ({ name: str(s.name), tokens: num(s.tokens) })).sort((x, y) => y.tokens - x.tokens),
    messages: m && {
      toolCalls: num(m.toolCallTokens), toolResults: num(m.toolResultTokens), assistant: num(m.assistantMessageTokens),
      user: num(m.userMessageTokens), attachments: num(m.attachmentTokens),
      byTool: list(m.toolCallsByType).map(t => ({ name: str(t.name), callTokens: num(t.callTokens), resultTokens: num(t.resultTokens) }))
        .sort((x, y) => y.callTokens + y.resultTokens - x.callTokens - x.resultTokens),
    },
  };
}

/** The plan's rate limits: the server's rows when sent that way, else the named windows' utilization. */
function rateLimits(r: unknown): RateLimit[] {
  if (!r || typeof r !== 'object') { return []; }
  const o = r as Json;
  if (Array.isArray(o.limits)) {
    return list(o.limits).map(l => ({
      label: str(l.scope?.model?.display_name) || str(l.scope?.surface?.display_name) || str(l.kind).replace(/_/g, ' '),
      percent: num(l.percent), resetsAt: str(l.resets_at) || null, severity: str(l.severity) || 'normal', active: l.is_active === true,
    }));
  }
  return Object.entries(o).filter(([, v]) => v && typeof v === 'object' && 'utilization' in (v as Json)).map(([k, v]) => {
    const percent = num((v as Json).utilization);
    return {
      label: k.replace(/_/g, ' '), percent, resetsAt: str((v as Json).resets_at) || null,
      severity: percent >= 90 ? 'critical' : percent >= 75 ? 'warning' : 'normal', active: false,
    };
  });
}

export function parseUsage(a: Json): SessionUsage {
  const s = (a.session ?? {}) as Json;
  const models = Object.entries((s.model_usage ?? {}) as Record<string, Json>).map(([model, u]) => ({
    model,
    inputTokens: num(u?.inputTokens), cacheReadTokens: num(u?.cacheReadInputTokens), cacheWriteTokens: num(u?.cacheCreationInputTokens),
    outputTokens: num(u?.outputTokens), costUsd: num(u?.costUSD),
  }));
  return {
    costUsd: num(s.total_cost_usd), apiMs: num(s.total_api_duration_ms),
    linesAdded: num(s.total_lines_added), linesRemoved: num(s.total_lines_removed),
    models, subscription: str(a.subscription_type) || null, rateLimits: rateLimits(a.rate_limits),
  };
}
