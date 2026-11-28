// Integrated terminals: each WebSocket on /api/terminal is one shell in a pseudo-terminal (ConPTY on Windows),
// as VS Code's terminal does. The protocol is small JSON messages:
//   client → server  {type:'input', data}            keystrokes
//                    {type:'resize', cols, rows}
//   server → client  {type:'ready', pid, shell}
//                    {type:'output', data}
//                    {type:'exit', code}
// Closing the socket kills the shell; the shell exiting closes the socket.

import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import pty from '@lydell/node-pty';
import type { WebSocket } from 'ws';

export interface ShellProfile {
  id: string;
  name: string;
  path: string;
  args: string[];
  /** Codicon for the terminal tab. */
  icon: string;
}

function onPath(exe: string): string | undefined {
  for (const dir of (process.env.PATH ?? '').split(process.platform === 'win32' ? ';' : ':')) {
    if (!dir) { continue; }
    const candidate = join(dir, exe);
    if (existsSync(candidate)) { return candidate; }
  }
  return undefined;
}

/** The shells this machine has, the default first (as VS Code's terminal profiles). */
export function detectProfiles(): ShellProfile[] {
  const profiles: ShellProfile[] = [];
  if (process.platform === 'win32') {
    const root = process.env.SystemRoot ?? 'C:\\Windows';
    const pwsh = onPath('pwsh.exe');
    if (pwsh) { profiles.push({ id: 'pwsh', name: 'PowerShell', path: pwsh, args: ['-NoLogo'], icon: 'terminal-powershell' }); }
    profiles.push({
      id: 'powershell', name: pwsh ? 'Windows PowerShell' : 'PowerShell',
      path: join(root, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe'), args: ['-NoLogo'], icon: 'terminal-powershell',
    });
    profiles.push({ id: 'cmd', name: 'Command Prompt', path: join(root, 'System32', 'cmd.exe'), args: [], icon: 'terminal-cmd' });
    const gitBash = ['C:\\Program Files\\Git\\bin\\bash.exe', 'C:\\Program Files (x86)\\Git\\bin\\bash.exe'].find(existsSync);
    if (gitBash) { profiles.push({ id: 'gitbash', name: 'Git Bash', path: gitBash, args: ['--login', '-i'], icon: 'terminal-bash' }); }
  } else {
    const shell = process.env.SHELL ?? '/bin/bash';
    profiles.push({ id: 'default', name: shell.split('/').pop() ?? 'shell', path: shell, args: ['-l'], icon: 'terminal-bash' });
  }
  return profiles.filter(p => existsSync(p.path));
}

function clampDimension(value: unknown, fallback: number): number {
  const n = Number(value);
  return Number.isInteger(n) && n >= 2 && n <= 1000 ? n : fallback;
}

export interface TerminalRequest {
  profile: string | null;
  cols: unknown;
  rows: unknown;
  cwd: string | null;
}

/** Starts a shell for one socket. Unknown profiles and missing folders fall back to the defaults. */
export function attachTerminal(socket: WebSocket, request: TerminalRequest, profiles: ShellProfile[]): void {
  const profile = profiles.find(p => p.id === request.profile) ?? profiles[0];
  if (!profile) {
    socket.send(JSON.stringify({ type: 'exit', code: -1, message: 'No shell found on this machine.' }));
    socket.close();
    return;
  }
  const cwd = request.cwd && existsSync(request.cwd) ? request.cwd : homedir();
  let shell: pty.IPty;
  try {
    shell = pty.spawn(profile.path, profile.args, {
      name: 'xterm-256color',
      cols: clampDimension(request.cols, 80),
      rows: clampDimension(request.rows, 24),
      cwd,
      env: { ...process.env, TERM_PROGRAM: 'CodeDesigner' } as Record<string, string>,
    });
  } catch (err) {
    socket.send(JSON.stringify({ type: 'exit', code: -1, message: `Could not start ${profile.name}: ${(err as Error).message}` }));
    socket.close();
    return;
  }

  const send = (message: object) => { if (socket.readyState === socket.OPEN) { socket.send(JSON.stringify(message)); } };
  send({ type: 'ready', pid: shell.pid, shell: profile.name, cwd });
  shell.onData(data => send({ type: 'output', data }));
  shell.onExit(({ exitCode }) => { send({ type: 'exit', code: exitCode }); socket.close(); });

  socket.on('message', raw => {
    let message: { type?: string; data?: unknown; cols?: unknown; rows?: unknown };
    try { message = JSON.parse(String(raw)); } catch { return; }
    if (message.type === 'input' && typeof message.data === 'string') {
      shell.write(message.data);
    } else if (message.type === 'resize') {
      try { shell.resize(clampDimension(message.cols, 80), clampDimension(message.rows, 24)); } catch { /* exited */ }
    }
  });
  socket.on('close', () => { try { shell.kill(); } catch { /* already gone */ } });
}
