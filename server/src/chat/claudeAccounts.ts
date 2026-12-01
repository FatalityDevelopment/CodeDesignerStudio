// More than one Claude subscription: Claude Code keeps one sign-in per configuration folder (~/.claude, or
// CLAUDE_CONFIG_DIR), so each account added here gets a folder of its own in the user data folder, and the chat,
// sign-in and status run Claude Code with CLAUDE_CONFIG_DIR pointing there. The default account is Claude Code's
// own (~/.claude, the one terminals use).
//
// So that every account works the same, an added account's folder shares the default one's agents, skills,
// commands and plugins (directory junctions on Windows, symbolic links elsewhere), and starts with a copy of its
// settings.json and CLAUDE.md.

import { randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { copyFile, lstat, mkdir, readdir, rm, rmdir, symlink, unlink } from 'node:fs/promises';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { userDataDir } from '../files.ts';
import { loadAccounts, saveAccounts } from './accounts.ts';

export interface ClaudeAccount { id: string; label: string }

const SHARED_DIRS = ['agents', 'skills', 'commands', 'plugins'];
const COPIED_FILES = ['settings.json', 'CLAUDE.md'];
const ID = /^[a-f0-9]{8}$/;

/** Claude Code's own configuration folder (the default account's). */
export function defaultConfigDir(): string {
  return process.env.CLAUDE_CONFIG_DIR || join(homedir(), '.claude');
}

export function accountDir(id: string): string {
  return join(userDataDir(), 'claude-accounts', id);
}

export async function listClaudeAccounts(): Promise<ClaudeAccount[]> {
  return (await loadAccounts()).claudeAccounts ?? [];
}

/** The configuration folder for an account id; undefined for the default account (or an unknown id). */
export async function configDirFor(id: string | null | undefined): Promise<string | undefined> {
  if (!id || !ID.test(id)) { return undefined; }
  return (await listClaudeAccounts()).some(a => a.id === id) ? accountDir(id) : undefined;
}

/** `env` with Claude Code pointed at an account's folder (unchanged for the default account). */
export function withConfigDir(env: NodeJS.ProcessEnv, dir: string | undefined): NodeJS.ProcessEnv {
  return dir ? { ...env, CLAUDE_CONFIG_DIR: dir } : env;
}

/** Shares the default account's agents, skills, commands and plugins, and copies its settings, into `dir`. */
export async function shareDefaults(dir: string, from = defaultConfigDir()): Promise<void> {
  await mkdir(dir, { recursive: true });
  for (const name of SHARED_DIRS) {
    const source = join(from, name);
    const target = join(dir, name);
    if (!existsSync(source) || existsSync(target)) { continue; }
    try { await symlink(source, target, 'junction'); } catch { /* not shared: the account starts without them */ }
  }
  for (const name of COPIED_FILES) {
    const source = join(from, name);
    const target = join(dir, name);
    if (existsSync(source) && !existsSync(target)) { await copyFile(source, target).catch(() => {}); }
  }
}

export async function addClaudeAccount(label: string): Promise<ClaudeAccount> {
  const name = label.trim().slice(0, 60);
  if (!name) { throw new Error('Name the account (your second subscription\'s email, or "Work").'); }
  const data = await loadAccounts();
  const account: ClaudeAccount = { id: randomBytes(4).toString('hex'), label: name };
  await shareDefaults(accountDir(account.id));
  data.claudeAccounts = [...(data.claudeAccounts ?? []), account];
  await saveAccounts(data);
  return account;
}

export async function renameClaudeAccount(id: string, label: string): Promise<void> {
  const data = await loadAccounts();
  const account = data.claudeAccounts?.find(a => a.id === id);
  if (!account || !label.trim()) { return; }
  account.label = label.trim().slice(0, 60);
  await saveAccounts(data);
}

/** Forgets an account and deletes its folder (its sign-in and chat history); shared folders are only unlinked. */
export async function removeClaudeAccount(id: string): Promise<void> {
  if (!ID.test(id)) { return; }
  const data = await loadAccounts();
  data.claudeAccounts = (data.claudeAccounts ?? []).filter(a => a.id !== id);
  await saveAccounts(data);
  const dir = accountDir(id);
  if (!existsSync(dir)) { return; }
  // The shared folders are links into the default account: remove the links, never what they point at.
  for (const name of await readdir(dir)) {
    const path = join(dir, name);
    // A junction is removed as an empty folder would be; a symbolic link by unlinking it.
    if ((await lstat(path)).isSymbolicLink()) { await rmdir(path).catch(() => unlink(path)); }
  }
  await rm(dir, { recursive: true, force: true });
}
