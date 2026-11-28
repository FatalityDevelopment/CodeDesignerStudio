// The command registry: every action in the workbench (menus, keybindings, the command palette, buttons) is a
// command with an id, as in VS Code. Features register theirs; nothing calls another feature directly.

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';

export interface Command {
  id: string;
  title: string;
  /** Shown before the title in the palette: `View: Toggle Panel`. */
  category?: string;
  /** Codicon for menus and buttons. */
  icon?: string;
  run: (...args: unknown[]) => unknown;
  /** Disabled commands show greyed out and do not run. */
  enabled?: () => boolean;
  /** Left out of the command palette (internal commands, ones that need arguments). */
  hidden?: boolean;
}

const registry = new Map<string, Command>();
/** Bumped on every change, so views listing commands re-render. */
const version = signal(0);

export function registerCommand(command: Command): Disposable {
  if (registry.has(command.id)) { throw new Error(`Command ${command.id} is already registered`); }
  registry.set(command.id, command);
  version.update(v => v + 1);
  return toDisposable(() => {
    if (registry.get(command.id) === command) {
      registry.delete(command.id);
      version.update(v => v + 1);
    }
  });
}

export function getCommand(id: string): Command | undefined {
  version();
  return registry.get(id);
}

export function allCommands(): Command[] {
  version();
  return [...registry.values()];
}

export function isEnabled(command: Command): boolean {
  return command.enabled ? command.enabled() : true;
}

/** Runs a command by id. Unknown or disabled commands are reported, not thrown, as a UI action has no caller to catch. */
export async function executeCommand(id: string, ...args: unknown[]): Promise<unknown> {
  const command = registry.get(id);
  if (!command) {
    console.warn(`Command not found: ${id}`);
    return undefined;
  }
  if (!isEnabled(command)) { return undefined; }
  try {
    return await command.run(...args);
  } catch (err) {
    console.error(`Command ${id} failed`, err);
    onCommandError?.(command, err);
    return undefined;
  }
}

let onCommandError: ((command: Command, err: unknown) => void) | undefined;

/** Where command failures are shown (the notifications); set once by the workbench. */
export function setCommandErrorHandler(handler: (command: Command, err: unknown) => void): void {
  onCommandError = handler;
}

export function commandLabel(command: Command): string {
  return command.category ? `${command.category}: ${command.title}` : command.title;
}

/**
 * The palette's search: every word of the query must appear in the label (case-insensitive). Labels that start
 * with the query rank first, then those where it starts a word, then the rest, each alphabetically.
 */
export function searchCommands(commands: Command[], query: string): Command[] {
  const q = query.trim().toLowerCase();
  const visible = commands.filter(c => !c.hidden);
  const byLabel = (a: Command, b: Command) => commandLabel(a).localeCompare(commandLabel(b));
  if (!q) { return visible.sort(byLabel); }
  const words = q.split(/\s+/);
  const rank = (c: Command) => {
    const label = commandLabel(c).toLowerCase();
    const title = c.title.toLowerCase();
    if (title.startsWith(q) || label.startsWith(q)) { return 0; }
    if (new RegExp(`\\b${escapeRegExp(words[0])}`).test(label)) { return 1; }
    return 2;
  };
  return visible
    .filter(c => { const label = commandLabel(c).toLowerCase(); return words.every(w => label.includes(w)); })
    .sort((a, b) => rank(a) - rank(b) || byLabel(a, b));
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** For tests: forget every command. */
export function resetCommandsForTests(): void {
  registry.clear();
  version.update(v => v + 1);
}
