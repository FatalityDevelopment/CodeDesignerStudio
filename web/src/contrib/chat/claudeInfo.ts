// What Claude Code offers for the open folder and account: its models (each with the exact model it runs), agents
// and commands (skills). Loaded from the server (which asks Claude Code), again when the account, Claude Code's
// path or the folder changes.

import { chosenAccount } from '../accounts/claudeAccounts';
import { effect, signal, untracked } from '../../base/signals';
import { getSetting } from '../../platform/configuration';
import { workspaceFolder } from '../files/workspace';

export interface ClaudeModel { value: string; resolvedModel: string; displayName: string; description: string; effortLevels: string[] }
export interface ClaudeAgent { name: string; description: string; model?: string }
export interface ClaudeCommand { name: string; description: string; argumentHint: string; builtin: boolean }
export interface Capabilities { models: ClaudeModel[]; agents: ClaudeAgent[]; commands: ClaudeCommand[] }

export const capabilities = signal<Capabilities | null>(null);
export const capabilitiesError = signal<string | null>(null);
export const capabilitiesLoading = signal(false);

let request = 0;
let retry: ReturnType<typeof setTimeout> | undefined;

/** Loads them if they are not there yet (views call this as they open). */
export function ensureCapabilities(): void {
  if (!capabilities() && !capabilitiesLoading()) { void loadCapabilities(); }
}

export async function loadCapabilities(refresh = false): Promise<void> {
  clearTimeout(retry);
  const id = ++request;
  capabilitiesLoading.set(true);
  const params = new URLSearchParams({
    claudePath: getSetting<string>('chat.claude.path'),
    cwd: workspaceFolder() ?? '',
    auth: chosenAccount().auth,
    account: chosenAccount().claudeAccount ?? '',
    ...(refresh ? { refresh: '1' } : {}),
  });
  try {
    const res = await fetch(`/api/claude/capabilities?${params}`);
    const body = await res.json();
    if (id !== request) { return; }
    if (!res.ok) { capabilitiesError.set(body.error ?? 'Claude Code did not answer.'); scheduleRetry(); return; }
    capabilities.set(body);
    capabilitiesError.set(null);
  } catch {
    if (id === request) { capabilitiesError.set('The Code Designer server is not running.'); scheduleRetry(); }
  } finally {
    if (id === request) { capabilitiesLoading.set(false); }
  }
}

/** A failed load (the server restarting, Claude Code busy) tries again shortly. */
function scheduleRetry(): void {
  clearTimeout(retry);
  retry = setTimeout(() => void loadCapabilities(), 5000);
}

/** Reloads when what decides the answer changes (after the settings are registered). */
export function followCapabilities(): void {
  effect(() => {
    workspaceFolder();
    getSetting('chat.claude.account');
    getSetting('chat.claude.path');
    untracked(() => void loadCapabilities());
  });
}

/** The models to offer, the chosen one included even when Claude Code does not list it. */
export function modelChoices(current: string): ClaudeModel[] {
  const models = capabilities()?.models ?? [];
  if (current && !models.some(m => m.value === current)) {
    return [...models, { value: current, resolvedModel: current, displayName: current, description: 'Set in settings', effortLevels: [] }];
  }
  return models;
}

/** User and plugin skills and commands (not Claude Code's built-in ones), for `/` in the chat. */
export function skillCommands(): ClaudeCommand[] {
  return (capabilities()?.commands ?? []).filter(c => !c.builtin);
}
