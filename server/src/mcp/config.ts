// MCP servers as Claude Code configures them, so a server registered here is the one the chat (and the `claude`
// command) uses. Three scopes, as Claude Code has them:
// - user:    ~/.claude.json mcpServers, in every folder;
// - local:   ~/.claude.json projects[<folder>].mcpServers, in one folder, private;
// - project: <folder>/.mcp.json, in one folder, shared with the repository.
// Reading is direct; adding and removing go through `claude mcp add-json` / `remove`, which own the files.

import { execFile } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { findClaudeCli } from '../chat/claudeCli.ts';

export type McpScope = 'user' | 'local' | 'project';

export interface McpServerConfig {
  name: string;
  scope: McpScope;
  type: 'stdio' | 'http' | 'sse';
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  headers?: Record<string, string>;
}

function samePath(a: string, b: string): boolean {
  const norm = (p: string) => p.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  return norm(a) === norm(b);
}

function toConfig(name: string, scope: McpScope, raw: any): McpServerConfig | null {
  if (!raw || typeof raw !== 'object') { return null; }
  const strings = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : []);
  const record = (v: unknown) => (v && typeof v === 'object'
    ? Object.fromEntries(Object.entries(v as object).filter(([, x]) => typeof x === 'string')) as Record<string, string> : {});
  const type = raw.type === 'http' || raw.type === 'sse' ? raw.type : (typeof raw.url === 'string' && !raw.command ? 'http' : 'stdio');
  if (type === 'stdio' && typeof raw.command !== 'string') { return null; }
  if (type !== 'stdio' && typeof raw.url !== 'string') { return null; }
  return type === 'stdio'
    ? { name, scope, type, command: raw.command, args: strings(raw.args), env: record(raw.env) }
    : { name, scope, type, url: raw.url, headers: record(raw.headers) };
}

/** Every configured server for a folder (or just the user's, without one). */
export async function listMcpServers(cwd: string | null): Promise<McpServerConfig[]> {
  const servers: McpServerConfig[] = [];
  let claudeJson: any = {};
  try { claudeJson = JSON.parse(await readFile(join(homedir(), '.claude.json'), 'utf8')); } catch { /* none */ }
  for (const [name, raw] of Object.entries(claudeJson.mcpServers ?? {})) {
    const c = toConfig(name, 'user', raw);
    if (c) { servers.push(c); }
  }
  if (cwd) {
    const project = Object.entries(claudeJson.projects ?? {}).find(([path]) => samePath(path, cwd))?.[1] as any;
    for (const [name, raw] of Object.entries(project?.mcpServers ?? {})) {
      const c = toConfig(name, 'local', raw);
      if (c) { servers.push(c); }
    }
    try {
      const mcpJson = JSON.parse(await readFile(join(cwd, '.mcp.json'), 'utf8'));
      for (const [name, raw] of Object.entries(mcpJson.mcpServers ?? {})) {
        const c = toConfig(name, 'project', raw);
        if (c) { servers.push(c); }
      }
    } catch { /* none */ }
  }
  return servers;
}

/** For the page: environment values and header values hidden (they are often keys). */
export function redact(server: McpServerConfig): McpServerConfig {
  const hide = (r?: Record<string, string>) => (r ? Object.fromEntries(Object.keys(r).map(k => [k, '••••'])) : undefined);
  return { ...server, env: hide(server.env), headers: hide(server.headers) };
}

export const NAME = /^[A-Za-z0-9_-]{1,64}$/;

export function validateNew(server: McpServerConfig): string | null {
  if (!NAME.test(server.name)) { return 'A name is letters, digits, - and _ (up to 64).'; }
  if (!['user', 'local', 'project'].includes(server.scope)) { return 'Unknown scope.'; }
  if (server.type === 'stdio') {
    if (!server.command?.trim()) { return 'A command is needed.'; }
  } else if (server.type === 'http' || server.type === 'sse') {
    try { const u = new URL(server.url ?? ''); if (!/^https?:$/.test(u.protocol)) { return 'The URL must be http or https.'; } } catch { return 'The URL is not valid.'; }
  } else {
    return 'Unknown transport.';
  }
  return null;
}

/** The JSON `claude mcp add-json` takes. */
export function addJson(server: McpServerConfig): string {
  return JSON.stringify(server.type === 'stdio'
    ? { type: 'stdio', command: server.command, args: server.args ?? [], env: server.env ?? {} }
    : { type: server.type, url: server.url, headers: server.headers ?? {} });
}

function claude(args: string[], cwd: string | null, claudePath: string | null): Promise<void> {
  const path = findClaudeCli(claudePath);
  if (!path) { return Promise.reject(new Error('Claude Code is not installed.')); }
  return new Promise((resolve, reject) => {
    execFile(path, args, { cwd: cwd ?? homedir(), windowsHide: true, timeout: 30_000 }, (err, stdout, stderr) => {
      if (err) { reject(new Error((String(stderr) || String(stdout) || err.message).trim().split('\n').slice(-2).join(' '))); } else { resolve(); }
    });
  });
}

export function addMcpServer(server: McpServerConfig, cwd: string | null, claudePath: string | null): Promise<void> {
  return claude(['mcp', 'add-json', '--scope', server.scope, server.name, addJson(server)], server.scope === 'user' ? null : cwd, claudePath);
}

export function removeMcpServer(name: string, scope: McpScope, cwd: string | null, claudePath: string | null): Promise<void> {
  return claude(['mcp', 'remove', '--scope', scope, name], scope === 'user' ? null : cwd, claudePath);
}
