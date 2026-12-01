// Account credentials the server keeps, in the user data folder on this machine only: an Anthropic API key for
// the chat (handed to Claude Code through its environment), a GitHub token for private emulator releases, and the
// extra Claude accounts (claudeAccounts.ts; their sign-ins stay in Claude Code's own files). The page only ever sees
// secrets masked.

import { existsSync } from 'node:fs';
import { chmod, readFile, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { userDataDir } from '../files.ts';

const FILE = () => join(userDataDir(), 'accounts.json');

export interface Stored { anthropicApiKey?: string; githubToken?: string; claudeAccounts?: Array<{ id: string; label: string }> }

export async function loadAccounts(): Promise<Stored> {
  try { return JSON.parse(await readFile(FILE(), 'utf8')) as Stored; } catch { return {}; }
}

export async function saveAccounts(data: Stored): Promise<void> {
  if (!data.anthropicApiKey && !data.githubToken && !data.claudeAccounts?.length) { if (existsSync(FILE())) { await rm(FILE()); } return; }
  await writeFile(FILE(), JSON.stringify(data), { mode: 0o600 });
  await chmod(FILE(), 0o600).catch(() => {});
}

/** `sk-ant-api03-…abcd`: enough to recognise the key, not to use it. */
export function maskKey(key: string): string {
  return key.length <= 16 ? '••••' : `${key.slice(0, 10)}…${key.slice(-4)}`;
}

export function isPlausibleAnthropicKey(key: string): boolean {
  return /^sk-ant-[A-Za-z0-9_-]{20,}$/.test(key.trim());
}

export async function anthropicKey(): Promise<string | null> {
  return (await loadAccounts()).anthropicApiKey ?? null;
}

export async function setAnthropicKey(key: string | null): Promise<void> {
  const data = await loadAccounts();
  if (key) { data.anthropicApiKey = key.trim(); } else { delete data.anthropicApiKey; }
  await saveAccounts(data);
}

export async function anthropicKeySummary(): Promise<{ set: boolean; masked: string | null }> {
  const key = await anthropicKey();
  return { set: !!key, masked: key ? maskKey(key) : null };
}

export async function githubToken(): Promise<string | null> {
  return (await loadAccounts()).githubToken ?? null;
}

export async function setGithubToken(token: string | null): Promise<void> {
  const data = await loadAccounts();
  if (token) { data.githubToken = token.trim(); } else { delete data.githubToken; }
  await saveAccounts(data);
}
