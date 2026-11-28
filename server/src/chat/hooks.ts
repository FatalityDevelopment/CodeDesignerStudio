// Hooks as Claude Code configures them: shell commands it runs at points of a conversation (before or after a tool,
// when a prompt is sent, when Claude stops...), in its settings files:
//   user     ~/.claude/settings.json
//   project  <folder>/.claude/settings.json        (shared with the repository)
//   local    <folder>/.claude/settings.local.json  (this machine only)
// under `hooks: { <Event>: [ { matcher?, hooks: [ { type: 'command', command, timeout? } ] } ] }`. Editing keeps
// every other setting in the file.

import { existsSync } from 'node:fs';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';

export type HookScope = 'user' | 'project' | 'local';

export const HOOK_EVENTS = [
  'PreToolUse', 'PostToolUse', 'UserPromptSubmit', 'Stop', 'SubagentStop', 'SessionStart', 'SessionEnd', 'Notification', 'PreCompact',
] as const;
export type HookEvent = typeof HOOK_EVENTS[number];

export interface Hook {
  scope: HookScope;
  event: string;
  matcher: string;
  command: string;
  timeout?: number;
  /** Where it is in the file, to remove it. */
  group: number;
  index: number;
  path: string;
}

export function settingsFile(scope: HookScope, cwd: string | null): string | null {
  if (scope === 'user') { return join(homedir(), '.claude', 'settings.json'); }
  if (!cwd) { return null; }
  return join(cwd, '.claude', scope === 'project' ? 'settings.json' : 'settings.local.json');
}

async function readSettings(path: string): Promise<Record<string, any>> {
  if (!existsSync(path)) { return {}; }
  const text = await readFile(path, 'utf8');
  if (!text.trim()) { return {}; }
  const parsed = JSON.parse(text);
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) { throw new Error(`${path} does not hold a settings object.`); }
  return parsed;
}

/** The hooks in one settings object, flattened. */
export function hooksIn(settings: Record<string, any>, scope: HookScope, path: string): Hook[] {
  const out: Hook[] = [];
  for (const [event, groups] of Object.entries(settings.hooks ?? {})) {
    if (!Array.isArray(groups)) { continue; }
    groups.forEach((g: any, group: number) => {
      (Array.isArray(g?.hooks) ? g.hooks : []).forEach((h: any, index: number) => {
        if (h?.type !== 'command' || typeof h.command !== 'string') { return; }
        out.push({ scope, event, matcher: typeof g.matcher === 'string' ? g.matcher : '', command: h.command, ...(typeof h.timeout === 'number' ? { timeout: h.timeout } : {}), group, index, path });
      });
    });
  }
  return out;
}

export async function listHooks(cwd: string | null): Promise<{ hooks: Hook[]; errors: string[] }> {
  const hooks: Hook[] = [];
  const errors: string[] = [];
  for (const scope of ['user', 'project', 'local'] as HookScope[]) {
    const path = settingsFile(scope, cwd);
    if (!path) { continue; }
    try { hooks.push(...hooksIn(await readSettings(path), scope, path)); }
    catch (err) { errors.push(`${path}: ${(err as Error).message}`); }
  }
  return { hooks, errors };
}

/** Adds a hook to a settings object (into the group with the same matcher, if there is one). */
export function withHook(settings: Record<string, any>, event: string, matcher: string, command: string, timeout?: number): Record<string, any> {
  const next = structuredClone(settings);
  next.hooks ??= {};
  next.hooks[event] ??= [];
  const hook = { type: 'command', command, ...(timeout ? { timeout } : {}) };
  const group = next.hooks[event].find((g: any) => (g?.matcher ?? '') === matcher);
  if (group) { group.hooks = [...(group.hooks ?? []), hook]; }
  else { next.hooks[event].push(matcher ? { matcher, hooks: [hook] } : { hooks: [hook] }); }
  return next;
}

/** Removes one hook, and the group, event and `hooks` key when they are left empty. */
export function withoutHook(settings: Record<string, any>, event: string, group: number, index: number): Record<string, any> {
  const next = structuredClone(settings);
  const groups = next.hooks?.[event];
  if (!Array.isArray(groups) || !groups[group]?.hooks?.[index]) { throw new Error('That hook is no longer there.'); }
  groups[group].hooks.splice(index, 1);
  if (!groups[group].hooks.length) { groups.splice(group, 1); }
  if (!groups.length) { delete next.hooks[event]; }
  if (!Object.keys(next.hooks).length) { delete next.hooks; }
  return next;
}

export function validateHook(event: string, command: string, timeout: unknown): string | null {
  if (!(HOOK_EVENTS as readonly string[]).includes(event)) { return `Unknown event ${event}.`; }
  if (!command.trim()) { return 'A command is needed.'; }
  if (timeout !== undefined && timeout !== null && (typeof timeout !== 'number' || timeout <= 0 || timeout > 3600)) { return 'The timeout is seconds, 1 to 3600.'; }
  return null;
}

async function update(scope: HookScope, cwd: string | null, change: (s: Record<string, any>) => Record<string, any>): Promise<void> {
  const path = settingsFile(scope, cwd);
  if (!path) { throw new Error('Open a folder for project hooks.'); }
  const next = change(await readSettings(path));
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, `${JSON.stringify(next, null, 2)}\n`);
}

export function addHook(scope: HookScope, cwd: string | null, event: string, matcher: string, command: string, timeout?: number): Promise<void> {
  return update(scope, cwd, s => withHook(s, event, matcher.trim(), command.trim(), timeout));
}

export function removeHook(scope: HookScope, cwd: string | null, event: string, group: number, index: number): Promise<void> {
  return update(scope, cwd, s => withoutHook(s, event, group, index));
}
