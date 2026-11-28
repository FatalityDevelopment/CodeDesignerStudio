// Is an MCP server up? Connect the way a client does (initialize, then tools/list) and report what it says:
// connected with its tools, failed with why, or asking for a sign-in. Stdio servers are started and stopped again;
// HTTP servers get two JSON-RPC requests.

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join, extname } from 'node:path';
import type { McpServerConfig } from './config.ts';

export interface McpHealth {
  status: 'connected' | 'failed' | 'needs-auth';
  serverName?: string;
  serverVersion?: string;
  tools: Array<{ name: string; description: string }>;
  error?: string;
  ms: number;
}

const TIMEOUT_MS = 20_000;
const PROTOCOL = '2025-06-18';
const CLIENT = { name: 'code-designer', version: '0.1.0' };

const initialize = (id: number) => ({ jsonrpc: '2.0', id, method: 'initialize', params: { protocolVersion: PROTOCOL, capabilities: {}, clientInfo: CLIENT } });
const toolsList = (id: number) => ({ jsonrpc: '2.0', id, method: 'tools/list', params: {} });

function tools(result: any): McpHealth['tools'] {
  return (Array.isArray(result?.tools) ? result.tools : []).map((t: any) => ({ name: String(t?.name ?? ''), description: String(t?.description ?? '') }));
}

/** A command as Windows can start it without a shell: `npx` → the npx.cmd on PATH, run through cmd.exe. */
export function resolveCommand(command: string, args: string[]): { file: string; args: string[] } {
  if (process.platform !== 'win32') { return { file: command, args }; }
  let file = command;
  if (!extname(command) || !existsSync(command)) {
    for (const dir of (process.env.PATH ?? '').split(';')) {
      if (!dir) { continue; }
      const found = ['.exe', '.cmd', '.bat', ''].map(ext => join(dir, command + ext)).find(p => extname(p) && existsSync(p));
      if (found) { file = found; break; }
    }
  }
  if (/\.(cmd|bat)$/i.test(file)) {
    // Batch files need cmd.exe; arguments are quoted as cmd expects.
    const quote = (a: string) => (/^[\w\-.:\\/=@]+$/.test(a) ? a : `"${a.replace(/"/g, '""')}"`);
    return { file: process.env.ComSpec ?? 'cmd.exe', args: ['/d', '/s', '/c', [quote(file), ...args.map(quote)].join(' ')] };
  }
  return { file, args };
}

function checkStdio(server: McpServerConfig): Promise<McpHealth> {
  const started = Date.now();
  return new Promise(resolve => {
    const { file, args } = resolveCommand(server.command!, server.args ?? []);
    let child;
    try {
      child = spawn(file, args, { env: { ...process.env, ...server.env }, windowsHide: true, windowsVerbatimArguments: file.toLowerCase().endsWith('cmd.exe') });
    } catch (err) {
      resolve({ status: 'failed', tools: [], error: (err as Error).message, ms: 0 });
      return;
    }
    let stderr = '';
    let buffer = '';
    let info: { name?: string; version?: string } = {};
    let finished = false;
    const finish = (health: Omit<McpHealth, 'ms'>) => {
      if (finished) { return; }
      finished = true;
      clearTimeout(timer);
      try { child.stdin.end(); child.kill(); } catch { /* gone */ }
      resolve({ ...health, ms: Date.now() - started });
    };
    const timer = setTimeout(() => finish({ status: 'failed', tools: [], error: `No answer within ${TIMEOUT_MS / 1000} seconds.${stderr ? ` ${stderr.trim().split('\n').slice(-2).join(' ')}` : ''}` }), TIMEOUT_MS);
    const send = (m: object) => { try { child.stdin.write(`${JSON.stringify(m)}\n`); } catch { /* closed */ } };
    child.on('error', err => finish({ status: 'failed', tools: [], error: err.message }));
    child.on('exit', code => finish({ status: 'failed', tools: [], error: `It exited (code ${code}).${stderr ? ` ${stderr.trim().split('\n').slice(-2).join(' ')}` : ''}` }));
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (d: string) => { stderr = (stderr + d).slice(-2000); });
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (chunk: string) => {
      buffer += chunk;
      let nl: number;
      while ((nl = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, nl).trim();
        buffer = buffer.slice(nl + 1);
        let message: any;
        try { message = JSON.parse(line); } catch { continue; }
        if (message.id === 1) {
          if (message.error) { finish({ status: 'failed', tools: [], error: message.error.message ?? 'initialize failed' }); return; }
          info = message.result?.serverInfo ?? {};
          send({ jsonrpc: '2.0', method: 'notifications/initialized' });
          send(toolsList(2));
        } else if (message.id === 2) {
          finish({ status: 'connected', serverName: info.name, serverVersion: info.version, tools: tools(message.result) });
        }
      }
    });
    send(initialize(1));
  });
}

/** Reads a JSON-RPC answer from an HTTP response that is JSON or an event stream. */
async function rpcAnswer(res: Response): Promise<any> {
  const type = res.headers.get('content-type') ?? '';
  const text = await res.text();
  if (type.includes('text/event-stream')) {
    for (const line of text.split('\n')) {
      if (line.startsWith('data:')) { try { const m = JSON.parse(line.slice(5)); if (m.id !== undefined) { return m; } } catch { /* next */ } }
    }
    return null;
  }
  return JSON.parse(text);
}

async function checkHttp(server: McpServerConfig): Promise<McpHealth> {
  const started = Date.now();
  const ms = () => Date.now() - started;
  const headers: Record<string, string> = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...server.headers };
  try {
    const signal = AbortSignal.timeout(TIMEOUT_MS);
    const first = await fetch(server.url!, { method: 'POST', headers, body: JSON.stringify(initialize(1)), signal });
    if (first.status === 401 || first.status === 403) { return { status: 'needs-auth', tools: [], error: `The server asks for a sign-in (HTTP ${first.status}).`, ms: ms() }; }
    if (!first.ok) { return { status: 'failed', tools: [], error: `HTTP ${first.status}`, ms: ms() }; }
    const init = await rpcAnswer(first);
    if (init?.error) { return { status: 'failed', tools: [], error: init.error.message, ms: ms() }; }
    const session = first.headers.get('mcp-session-id');
    if (session) { headers['mcp-session-id'] = session; }
    headers['mcp-protocol-version'] = init?.result?.protocolVersion ?? PROTOCOL;
    await fetch(server.url!, { method: 'POST', headers, body: JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }), signal }).catch(() => {});
    const list = await rpcAnswer(await fetch(server.url!, { method: 'POST', headers, body: JSON.stringify(toolsList(2)), signal }));
    return { status: 'connected', serverName: init?.result?.serverInfo?.name, serverVersion: init?.result?.serverInfo?.version, tools: tools(list?.result), ms: ms() };
  } catch (err) {
    return { status: 'failed', tools: [], error: (err as Error).name === 'TimeoutError' ? `No answer within ${TIMEOUT_MS / 1000} seconds.` : (err as Error).message, ms: ms() };
  }
}

export function checkMcpServer(server: McpServerConfig): Promise<McpHealth> {
  return server.type === 'stdio' ? checkStdio(server) : checkHttp(server);
}
