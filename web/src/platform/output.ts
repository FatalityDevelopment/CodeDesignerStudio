// Output channels, as VS Code's Output panel: named logs a feature appends lines to ("Code Designer",
// "Ps2Emulator", ...). Each keeps its last MAX_LINES lines.

import { signal } from '../base/signals';

export const MAX_LINES = 10_000;

export interface OutputChannel {
  name: string;
  lines: string[];
}

export const channels = signal<OutputChannel[]>([]);
/** The channel the Output panel shows. */
export const selectedChannel = signal<string | null>(null);

function timestamp(): string {
  const d = new Date();
  const pad = (n: number, w = 2) => String(n).padStart(w, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
}

export interface Channel {
  name: string;
  append(text: string): void;
  /** One line, prefixed with the time and level, as VS Code's log channels. */
  info(text: string): void;
  warn(text: string): void;
  error(text: string): void;
  clear(): void;
  show(): void;
}

let showHandler: (name: string) => void = () => {};

/** How the workbench reveals the Output panel; set once by it. */
export function setShowChannelHandler(handler: (name: string) => void): void {
  showHandler = handler;
}

export function appendToChannel(name: string, text: string): void {
  const incoming = text.split(/\r?\n/);
  channels.update(list => {
    const found = list.find(c => c.name === name);
    const lines = [...(found?.lines ?? []), ...incoming];
    const channel = { name, lines: lines.length > MAX_LINES ? lines.slice(lines.length - MAX_LINES) : lines };
    return found ? list.map(c => (c.name === name ? channel : c)) : [...list, channel];
  });
  if (selectedChannel() === null) { selectedChannel.set(name); }
}

export function getChannel(name: string): Channel {
  const log = (level: string) => (text: string) => appendToChannel(name, `${timestamp()} [${level}] ${text}`);
  return {
    name,
    append: text => appendToChannel(name, text),
    info: log('info'),
    warn: log('warning'),
    error: log('error'),
    clear: () => channels.update(list => list.map(c => (c.name === name ? { ...c, lines: [] } : c))),
    show: () => { selectedChannel.set(name); showHandler(name); },
  };
}
