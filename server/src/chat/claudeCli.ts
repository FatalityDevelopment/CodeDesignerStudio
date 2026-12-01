// Finding the Claude Code CLI and asking it about its login. The CLI is run directly (no shell), so arguments and
// the user's text never pass through command-line quoting.

import { execFile, spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

/** Where `claude` lives: an explicit path, then PATH, then the npm and native installers' locations. */
export function findClaudeCli(explicit?: string | null): string | null {
  if (explicit) { return existsSync(explicit) ? explicit : null; }
  const windows = process.platform === 'win32';
  const candidates: string[] = [];
  for (const dir of (process.env.PATH ?? '').split(windows ? ';' : ':')) {
    if (!dir) { continue; }
    candidates.push(join(dir, windows ? 'claude.exe' : 'claude'));
    // npm's shim folder: the real executable is in the package beside it.
    if (windows) { candidates.push(join(dir, 'node_modules', '@anthropic-ai', 'claude-code', 'bin', 'claude.exe')); }
  }
  if (windows) {
    candidates.push(join(process.env.APPDATA ?? '', 'npm', 'node_modules', '@anthropic-ai', 'claude-code', 'bin', 'claude.exe'));
    candidates.push(join(homedir(), '.local', 'bin', 'claude.exe'));
  } else {
    candidates.push(join(homedir(), '.local', 'bin', 'claude'), '/usr/local/bin/claude');
  }
  return candidates.find(c => existsSync(c)) ?? null;
}

function run(file: string, args: string[], timeoutMs = 15_000, env?: NodeJS.ProcessEnv): Promise<{ stdout: string; code: number }> {
  return new Promise(resolve => {
    execFile(file, args, { timeout: timeoutMs, windowsHide: true, env }, (err, stdout) => {
      const code = err && typeof (err as NodeJS.ErrnoException & { code?: unknown }).code === 'number'
        ? (err as unknown as { code: number }).code : err ? 1 : 0;
      resolve({ stdout: String(stdout ?? ''), code });
    });
  });
}

export interface ClaudeStatus {
  installed: boolean;
  path: string | null;
  version: string | null;
  loggedIn: boolean;
  /** As `claude auth status` reports it: claude.ai, console, none... */
  authMethod: string | null;
  /** Shown to the user: the account's email or organization, when the CLI says. */
  account: string | null;
  subscription: string | null;
}

/** Claude Code with its configuration in `configDir` (an added account's), or its own. */
function envFor(configDir?: string): NodeJS.ProcessEnv | undefined {
  return configDir ? { ...process.env, CLAUDE_CONFIG_DIR: configDir } : undefined;
}

export async function claudeStatus(explicit?: string | null, configDir?: string): Promise<ClaudeStatus> {
  const path = findClaudeCli(explicit);
  if (!path) { return { installed: false, path: null, version: null, loggedIn: false, authMethod: null, account: null, subscription: null }; }
  const [version, status] = await Promise.all([run(path, ['--version']), run(path, ['auth', 'status', '--json'], 15_000, envFor(configDir))]);
  let parsed: Record<string, unknown> = {};
  try { parsed = JSON.parse(status.stdout); } catch { /* older CLI: no JSON */ }
  const str = (v: unknown) => (typeof v === 'string' && v ? v : null);
  return {
    installed: true,
    path,
    version: version.stdout.trim().split(/\s/)[0] || null,
    loggedIn: parsed.loggedIn === true,
    authMethod: str(parsed.authMethod),
    account: str(parsed.email) ?? str(parsed.emailAddress) ?? str(parsed.orgName) ?? str(parsed.organizationName),
    subscription: str(parsed.subscriptionType) ?? str(parsed.subscription),
  };
}

/**
 * Starts `claude auth login` in a console window of its own (Windows), so the sign-in survives the page reloading
 * or this server restarting while the browser redirect is still to come. False where that is not possible.
 */
export function claudeLoginWindow(explicit?: string | null, configDir?: string, email?: string): boolean {
  const path = findClaudeCli(explicit);
  if (!path || process.platform !== 'win32') { return false; }
  // `start` opens a new console (inheriting CLAUDE_CONFIG_DIR); the quoted first argument is its window title.
  const extra = email && /^[^\s"<>|&^]+@[^\s"<>|&^]+$/.test(email) ? ['--email', email] : [];
  const child = spawn(process.env.ComSpec ?? 'cmd.exe', ['/d', '/c', 'start', '"Claude Code sign-in"', `"${path}"`, 'auth', 'login', ...extra], {
    detached: true, stdio: 'ignore', windowsVerbatimArguments: true, env: envFor(configDir),
  });
  child.unref();
  return true;
}

export async function claudeLogout(explicit?: string | null, configDir?: string): Promise<boolean> {
  const path = findClaudeCli(explicit);
  return !!path && (await run(path, ['auth', 'logout'], 15_000, envFor(configDir))).code === 0;
}
