// Keybindings: a key combination that runs a command, written as VS Code writes them (`ctrl+shift+p`, `f1`,
// `ctrl+\``). The workbench feeds every keydown to dispatchKeydown; the most recently registered match wins, so a
// feature can override a default.

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';
import { executeCommand } from './commands';

export interface KeyCombo {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  meta: boolean;
  /** Lower-case key name: `p`, `f1`, `pagedown`, `\``, `\\`, `escape`. */
  key: string;
}

export interface Keybinding {
  key: string;
  command: string;
  args?: unknown[];
  /** Only while this is true (e.g. while an editor is open). */
  when?: () => boolean;
}

interface Registered extends Keybinding { combo: KeyCombo; order: number }

const bindings: Registered[] = [];
const version = signal(0);
let order = 0;

export function parseKeybinding(text: string): KeyCombo {
  const parts = text.toLowerCase().split('+');
  // `ctrl++` would split into an empty last part: the key is `+`.
  const key = parts[parts.length - 1] === '' ? '+' : parts[parts.length - 1];
  const mods = new Set(parts.slice(0, -1));
  const combo = { ctrl: mods.has('ctrl'), shift: mods.has('shift'), alt: mods.has('alt'), meta: mods.has('meta') || mods.has('cmd'), key };
  if (!key) { throw new Error(`Keybinding has no key: ${text}`); }
  return combo;
}

/** The event's key, normalised as parseKeybinding writes it. */
export function eventKey(e: Pick<KeyboardEvent, 'key' | 'code'>): string {
  // With shift held, `key` is the shifted character (`P`, `?`); match on the physical key for letters and digits
  // so `ctrl+shift+p` works on every layout.
  if (/^Key[A-Z]$/.test(e.code)) { return e.code.slice(3).toLowerCase(); }
  if (/^Digit[0-9]$/.test(e.code)) { return e.code.slice(5); }
  if (e.code === 'Backquote') { return '`'; }
  if (e.code === 'Backslash') { return '\\'; }
  return e.key.toLowerCase();
}

export function matches(combo: KeyCombo, e: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'metaKey'>): boolean {
  return combo.ctrl === e.ctrlKey && combo.shift === e.shiftKey && combo.alt === e.altKey
    && combo.meta === e.metaKey && combo.key === eventKey(e);
}

/** `ctrl+shift+p` as the UI shows it: `Ctrl+Shift+P`. */
export function formatKeybinding(text: string): string {
  const c = parseKeybinding(text);
  const key = c.key.length === 1 ? c.key.toUpperCase()
    : c.key.replace(/^f(\d+)$/, 'F$1').replace(/^(\w)/, m => m.toUpperCase());
  return [c.ctrl && 'Ctrl', c.shift && 'Shift', c.alt && 'Alt', c.meta && 'Meta', key].filter(Boolean).join('+');
}

export function registerKeybinding(binding: Keybinding): Disposable {
  const entry: Registered = { ...binding, combo: parseKeybinding(binding.key), order: order++ };
  bindings.push(entry);
  version.update(v => v + 1);
  return toDisposable(() => {
    const i = bindings.indexOf(entry);
    if (i >= 0) { bindings.splice(i, 1); version.update(v => v + 1); }
  });
}

/** The binding a keydown would run, if any. */
export function findKeybinding(e: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'metaKey'>): Keybinding | undefined {
  let best: Registered | undefined;
  for (const b of bindings) {
    if (matches(b.combo, e) && (!b.when || b.when()) && (!best || b.order > best.order)) { best = b; }
  }
  return best;
}

/** Runs the command bound to a keydown; true when one ran (the caller then prevents the browser's default). */
export function dispatchKeydown(e: KeyboardEvent): boolean {
  const binding = findKeybinding(e);
  if (!binding) { return false; }
  e.preventDefault();
  e.stopPropagation();
  void executeCommand(binding.command, ...(binding.args ?? []));
  return true;
}

/** The first key shown for a command in menus and the palette. */
export function keybindingFor(command: string): string | undefined {
  version();
  const found = bindings.filter(b => b.command === command && !b.args).sort((a, b) => a.order - b.order)[0];
  return found ? formatKeybinding(found.key) : undefined;
}

export function allKeybindings(): Keybinding[] {
  version();
  return bindings.map(({ key, command, args, when }) => ({ key, command, args, when }));
}

/** For tests: forget every binding. */
export function resetKeybindingsForTests(): void {
  bindings.length = 0;
  version.update(v => v + 1);
}
