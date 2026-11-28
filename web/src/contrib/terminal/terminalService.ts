// Integrated terminals: each is an xterm.js terminal (VS Code's renderer) connected over a WebSocket to a shell the
// local server runs in a pseudo-terminal (server/src/terminal.ts). Terminals live here, not in the view, so they
// keep running and keep their scrollback while the panel is hidden.

import { Terminal, type ITheme } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { effect, signal, untracked } from '../../base/signals';
import { getSetting } from '../../platform/configuration';
import { workspaceFolder } from '../files/workspace';

export interface ShellProfile {
  id: string;
  name: string;
  icon: string;
}

export interface TerminalInstance {
  id: number;
  title: string;
  icon: string;
  profileId?: string;
  /** Where the shell starts; the server's home folder when unset. */
  cwd?: string;
  /** Typed into the shell once it is ready (Sign In runs `claude auth login` this way). */
  initialCommand?: string;
  status: 'starting' | 'running' | 'exited';
  /** The xterm and its element; created once, moved between hosts. */
  term: Terminal;
  fit: FitAddon;
  element: HTMLDivElement;
  opened: boolean;
  socket: WebSocket | null;
}

/** VS Code's Dark Modern terminal colours. */
const THEME: ITheme = {
  background: '#181818', foreground: '#cccccc', cursor: '#aeafad', selectionBackground: '#264f78',
  black: '#000000', red: '#cd3131', green: '#0dbc79', yellow: '#e5e510', blue: '#2472c8', magenta: '#bc3fbc', cyan: '#11a8cd', white: '#e5e5e5',
  brightBlack: '#666666', brightRed: '#f14c4c', brightGreen: '#23d18b', brightYellow: '#f5f543', brightBlue: '#3b8eea',
  brightMagenta: '#d670d6', brightCyan: '#29b8db', brightWhite: '#e5e5e5',
};

export const terminals = signal<TerminalInstance[]>([]);
export const activeTerminalId = signal<number | null>(null);
export const profiles = signal<ShellProfile[]>([]);

let nextId = 1;

export async function loadProfiles(): Promise<ShellProfile[]> {
  if (profiles().length) { return profiles(); }
  try {
    const res = await fetch('/api/terminal/profiles');
    if (res.ok) { profiles.set(await res.json()); }
  } catch {
    // Server not running: the terminal says so when it tries to connect.
  }
  return profiles();
}

function update(id: number, patch: Partial<TerminalInstance>): void {
  terminals.update(list => list.map(t => (t.id === id ? { ...t, ...patch } : t)));
}

function find(id: number): TerminalInstance | undefined {
  return terminals().find(t => t.id === id);
}

/** Ctrl+C copies when text is selected (else it reaches the shell), Ctrl+V pastes: VS Code's Windows defaults. */
function clipboardKeys(term: Terminal): void {
  term.attachCustomKeyEventHandler(e => {
    if (e.type !== 'keydown' || !e.ctrlKey || e.altKey || e.metaKey) { return true; }
    const key = e.key.toLowerCase();
    if (key === 'c' && !e.shiftKey && term.hasSelection()) {
      void navigator.clipboard?.writeText(term.getSelection());
      term.clearSelection();
      return false;
    }
    if (key === 'v' && !e.shiftKey) {
      e.preventDefault();
      void navigator.clipboard?.readText().then(text => term.paste(text)).catch(() => {});
      return false;
    }
    return true;
  });
}

/** xterm's options from the terminal.integrated.* settings. */
function terminalOptions() {
  return {
    fontFamily: getSetting<string>('terminal.integrated.fontFamily') || getSetting<string>('editor.fontFamily'),
    fontSize: getSetting<number>('terminal.integrated.fontSize'),
    cursorBlink: getSetting<boolean>('terminal.integrated.cursorBlinking'),
    cursorStyle: getSetting<'block' | 'underline' | 'bar' | 'line'>('terminal.integrated.cursorStyle').replace('line', 'bar') as 'block' | 'underline' | 'bar',
    scrollback: getSetting<number>('terminal.integrated.scrollback'),
  };
}

/** Applies settings changes to every open terminal (started once the settings are registered). */
export function followTerminalSettings(): void {
  effect(() => {
    const options = terminalOptions();
    for (const t of untracked(terminals)) {
      Object.assign(t.term.options, options);
      fitTerminal(t.id);
    }
  });
}

export async function createTerminal(profileId?: string, cwd?: string, initialCommand?: string): Promise<TerminalInstance> {
  const list = await loadProfiles();
  const preferred = getSetting<string>('terminal.integrated.defaultProfile.windows');
  const profile = list.find(p => p.id === profileId)
    ?? list.find(p => preferred && p.name.toLowerCase() === preferred.toLowerCase()) ?? list[0];
  const term = new Terminal({ ...terminalOptions(), lineHeight: 1, theme: THEME, allowProposedApi: false });
  const fit = new FitAddon();
  term.loadAddon(fit);
  clipboardKeys(term);
  term.onSelectionChange(() => {
    if (getSetting<boolean>('terminal.integrated.copyOnSelection') && term.hasSelection()) {
      void navigator.clipboard?.writeText(term.getSelection());
    }
  });
  const element = document.createElement('div');
  element.className = 'terminal-instance';
  const instance: TerminalInstance = {
    id: nextId++, title: profile?.name ?? 'terminal', icon: profile?.icon ?? 'terminal', profileId: profile?.id,
    cwd: cwd ?? workspaceFolder() ?? undefined, initialCommand, status: 'starting', term, fit, element, opened: false, socket: null,
  };
  terminals.update(l => [...l, instance]);
  activeTerminalId.set(instance.id);
  return instance;
}

let starting: Promise<TerminalInstance> | null = null;

/** Starts a terminal unless one runs or is starting (the panel opening on Terminal calls this). */
export function ensureTerminal(): void {
  if (terminals().length || starting) { return; }
  starting = createTerminal().finally(() => { starting = null; });
}

/** Puts a terminal's element in `host`; the first time, opens the xterm and connects its shell. */
export function attach(id: number, host: HTMLElement): void {
  const t = find(id);
  if (!t) { return; }
  if (t.element.parentElement !== host) { host.appendChild(t.element); }
  if (!t.opened) {
    t.term.open(t.element);
    t.opened = true;
    fitTerminal(id);
    connect(t);
  } else {
    fitTerminal(id);
  }
}

export function fitTerminal(id: number): void {
  const t = find(id);
  if (!t?.opened || !t.element.isConnected || t.element.clientWidth === 0) { return; }
  try { t.fit.fit(); } catch { /* not measurable yet */ }
}

function connect(t: TerminalInstance): void {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  const params = new URLSearchParams({ cols: String(t.term.cols), rows: String(t.term.rows) });
  if (t.profileId) { params.set('profile', t.profileId); }
  if (t.cwd) { params.set('cwd', t.cwd); }
  const socket = new WebSocket(`${scheme}://${location.host}/api/terminal?${params}`);
  t.socket = socket;
  let opened = false;
  const send = (message: object) => { if (socket.readyState === WebSocket.OPEN) { socket.send(JSON.stringify(message)); } };
  const input = t.term.onData(data => send({ type: 'input', data }));
  const resize = t.term.onResize(({ cols, rows }) => send({ type: 'resize', cols, rows }));

  socket.onopen = () => { opened = true; };
  socket.onmessage = e => {
    const message = JSON.parse(String(e.data)) as { type: string; data?: string; code?: number; message?: string; shell?: string };
    if (message.type === 'output' && message.data) { t.term.write(message.data); }
    else if (message.type === 'ready') {
      update(t.id, { status: 'running' });
      // Typed as if by the user, Enter included.
      if (t.initialCommand) { send({ type: 'input', data: `${t.initialCommand}\r` }); }
    }
    else if (message.type === 'exit') {
      if (message.message) { t.term.write(`\r\n\x1b[31m${message.message}\x1b[0m\r\n`); }
      t.term.write(`\r\n\x1b[90mThe terminal process exited with code ${message.code ?? '?'}.\x1b[0m\r\n`);
      update(t.id, { status: 'exited' });
    }
  };
  socket.onclose = () => {
    input.dispose();
    resize.dispose();
    if (!opened) {
      t.term.write('\x1b[31mCould not reach the Code Designer server.\x1b[0m\r\n'
        + 'Terminals need it: run \x1b[1mnpm start\x1b[0m in the server folder, then open a new terminal.\r\n');
    }
    if (find(t.id)?.status !== 'exited') { update(t.id, { status: 'exited' }); }
  };
}

export function killTerminal(id: number): void {
  const t = find(id);
  if (!t) { return; }
  t.socket?.close();
  t.term.dispose();
  t.element.remove();
  const rest = terminals().filter(x => x.id !== id);
  terminals.set(rest);
  if (activeTerminalId() === id) { activeTerminalId.set(rest[rest.length - 1]?.id ?? null); }
}

export function focusTerminal(id: number): void {
  activeTerminalId.set(id);
  requestAnimationFrame(() => find(id)?.term.focus());
}

export function clearTerminal(id: number): void {
  find(id)?.term.clear();
}
