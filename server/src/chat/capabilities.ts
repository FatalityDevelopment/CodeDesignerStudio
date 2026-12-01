// What Claude Code offers in a folder: its models (with the exact model each one resolves to and the effort
// levels it supports), its agents and its commands (skills included). Claude Code reports these in its answer to
// the control channel's `initialize` request, so this starts it briefly, asks, and stops it. Answers are cached
// for a few minutes per executable, folder and account.

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { anthropicKey } from './accounts.ts';
import { findClaudeCli } from './claudeCli.ts';

export interface ClaudeModel {
  /** What --model takes: an alias (`opus`) or a full name. */
  value: string;
  /** The exact model it runs: `claude-opus-5-5`. */
  resolvedModel: string;
  displayName: string;
  description: string;
  effortLevels: string[];
}

export interface ClaudeAgent { name: string; description: string; model?: string }
export interface ClaudeCommand { name: string; description: string; argumentHint: string; builtin: boolean }

export interface Capabilities {
  models: ClaudeModel[];
  agents: ClaudeAgent[];
  commands: ClaudeCommand[];
}

const TTL_MS = 5 * 60_000;
const cache = new Map<string, { at: number; value: Promise<Capabilities> }>();

/** The parts of the initialize answer the app uses, checked field by field. */
export function parseCapabilities(answer: Record<string, any>): Capabilities {
  const text = (v: unknown) => (typeof v === 'string' ? v : '');
  const models: ClaudeModel[] = (Array.isArray(answer.models) ? answer.models : [])
    .filter((m: any) => typeof m?.value === 'string')
    .map((m: any) => ({
      value: m.value,
      resolvedModel: text(m.resolvedModel) || m.value,
      displayName: text(m.displayName) || m.value,
      description: text(m.description),
      effortLevels: Array.isArray(m.supportedEffortLevels) ? m.supportedEffortLevels.filter((e: unknown) => typeof e === 'string') : [],
    }));
  const agents: ClaudeAgent[] = (Array.isArray(answer.agents) ? answer.agents : [])
    .filter((a: any) => typeof a?.name === 'string')
    .map((a: any) => ({ name: a.name, description: text(a.description), ...(typeof a.model === 'string' ? { model: a.model } : {}) }));
  const commands: ClaudeCommand[] = (Array.isArray(answer.commands) ? answer.commands : [])
    .filter((c: any) => typeof c?.name === 'string')
    .map((c: any) => ({ name: c.name, description: text(c.description), argumentHint: text(c.argumentHint), builtin: c.builtin === true }));
  return { models, agents, commands };
}

async function probe(path: string, cwd: string, auth: 'subscription' | 'apiKey', configDir?: string): Promise<Capabilities> {
  const env: NodeJS.ProcessEnv = { ...process.env };
  if (auth === 'apiKey') { const key = await anthropicKey(); if (key) { env.ANTHROPIC_API_KEY = key; } }
  else { delete env.ANTHROPIC_API_KEY; delete env.ANTHROPIC_AUTH_TOKEN; }
  if (configDir) { env.CLAUDE_CONFIG_DIR = configDir; }
  return new Promise((resolve, reject) => {
    const child = spawn(path, [
      '-p', '--input-format', 'stream-json', '--output-format', 'stream-json', '--verbose',
      '--permission-prompt-tool', 'stdio', '--no-session-persistence',
    ], { cwd, env, windowsHide: true });
    let buffer = '';
    const done = (fn: () => void) => { clearTimeout(timer); child.stdin.end(); child.kill(); fn(); };
    const timer = setTimeout(() => done(() => reject(new Error('Claude Code did not answer within 20 seconds'))), 20_000);
    child.on('error', err => done(() => reject(err)));
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (chunk: string) => {
      buffer += chunk;
      let nl: number;
      while ((nl = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, nl);
        buffer = buffer.slice(nl + 1);
        try {
          const message = JSON.parse(line);
          if (message.type === 'control_response' && message.response?.request_id === 'capabilities') {
            done(() => resolve(parseCapabilities(message.response.response ?? {})));
            return;
          }
        } catch { /* not JSON */ }
      }
    });
    child.stdin.write(`${JSON.stringify({ type: 'control_request', request_id: 'capabilities', request: { subtype: 'initialize', hooks: null } })}\n`);
  });
}

export function claudeCapabilities(options: { claudePath: string | null; cwd: string | null; auth: 'subscription' | 'apiKey'; refresh?: boolean; configDir?: string }): Promise<Capabilities> {
  const path = findClaudeCli(options.claudePath);
  if (!path) { return Promise.reject(new Error('Claude Code is not installed')); }
  const cwd = options.cwd && existsSync(options.cwd) ? options.cwd : process.env.USERPROFILE ?? process.env.HOME ?? '.';
  const key = `${path}|${cwd.toLowerCase()}|${options.auth}|${options.configDir ?? ''}`;
  const hit = cache.get(key);
  if (hit && !options.refresh && Date.now() - hit.at < TTL_MS) { return hit.value; }
  const value = probe(path, cwd, options.auth, options.configDir);
  cache.set(key, { at: Date.now(), value });
  value.catch(() => cache.delete(key));
  return value;
}
