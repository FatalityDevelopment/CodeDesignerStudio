// The quick input at the top of the window: the command palette (`>`), quick open (open editors and anything a
// feature offers, such as the workspace's files), pick lists (showQuickPick) and input boxes driven by what is
// typed (the file dialog), as VS Code's.

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';

export interface QuickPickItem {
  label: string;
  description?: string;
  detail?: string;
  icon?: string;
  /** Right-aligned, e.g. a keybinding. */
  keybinding?: string;
  disabled?: boolean;
  /** Anything the caller wants back with the pick. */
  data?: unknown;
}

/** Something quick open lists (without a prefix): the workspace's files, memory regions... */
export interface QuickOpenProvider {
  id: string;
  /** The heading its rows show under. */
  label: string;
  items: (query: string) => Array<QuickPickItem & { run: () => void }> | Promise<Array<QuickPickItem & { run: () => void }>>;
}

export interface QuickInputRequest {
  /** 'commands' and 'open' are the built-in modes; 'pick' shows `items` or what `provide` gives. */
  mode: 'commands' | 'open' | 'pick';
  value: string;
  title?: string;
  placeholder?: string;
  items?: QuickPickItem[];
  /** Items for the typed value (already filtered: the widget does not filter them again). */
  provide?: (value: string) => QuickPickItem[] | Promise<QuickPickItem[]>;
  /**
   * Enter: return a string to stay open with that as the new value (navigating into a folder), anything else
   * closes. Without it, Enter picks the highlighted item.
   */
  accept?: (value: string, item: QuickPickItem | undefined) => Promise<string | void> | string | void;
  /** Tab completes the value from the highlighted item (file dialogs). */
  complete?: (item: QuickPickItem) => string;
  resolve?: (picked: QuickPickItem | undefined) => void;
}

export const quickInput = signal<QuickInputRequest | null>(null);

const providers = signal<QuickOpenProvider[]>([]);

export function registerQuickOpenProvider(provider: QuickOpenProvider): Disposable {
  providers.update(list => [...list, provider]);
  return toDisposable(() => providers.update(list => list.filter(p => p !== provider)));
}

export function quickOpenProviders(): QuickOpenProvider[] {
  return providers();
}

export function showCommandPalette(value = ''): void {
  quickInput()?.resolve?.(undefined);
  quickInput.set({ mode: 'commands', value });
}

export function showQuickOpen(value = ''): void {
  quickInput()?.resolve?.(undefined);
  quickInput.set({ mode: 'open', value });
}

/** Asks the user to pick one item; undefined when they cancel. */
export function showQuickPick(items: QuickPickItem[], placeholder?: string): Promise<QuickPickItem | undefined> {
  return new Promise(resolve => {
    quickInput()?.resolve?.(undefined);
    quickInput.set({ mode: 'pick', value: '', placeholder, items, resolve });
  });
}

/** Asks for a line of text (a name, a line number); undefined when cancelled. */
export function showInputBox(options: { title?: string; value?: string; placeholder?: string; validate?: (value: string) => string | undefined }): Promise<string | undefined> {
  return new Promise(resolve => {
    quickInput()?.resolve?.(undefined);
    let result: string | undefined;
    quickInput.set({
      mode: 'pick', value: options.value ?? '', title: options.title, placeholder: options.placeholder,
      provide: value => {
        const error = options.validate?.(value);
        return [{ label: error ?? `Press Enter to confirm or Escape to cancel`, disabled: !!error, icon: error ? 'error' : undefined }];
      },
      accept: value => {
        if (options.validate?.(value)) { return value; }
        result = value;
      },
      resolve: () => resolve(result),
    });
  });
}

export function closeQuickInput(picked?: QuickPickItem): void {
  const current = quickInput();
  quickInput.set(null);
  current?.resolve?.(picked);
}

/** Every word of the query appears in the text (case-insensitive). */
export function matchesQuery(text: string, query: string): boolean {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const hay = text.toLowerCase();
  return words.every(w => hay.includes(w));
}

/**
 * Quick open's file matching, as VS Code's: the query's characters appear in order in the path (separators and
 * spaces ignored). Scores favour matches in the file name and consecutive runs; null when no match.
 */
export function fuzzyScore(path: string, query: string): number | null {
  const q = query.replace(/[\s\\/]/g, '').toLowerCase();
  if (!q) { return 0; }
  const hay = path.toLowerCase();
  const nameStart = Math.max(hay.lastIndexOf('/'), hay.lastIndexOf('\\')) + 1;
  let score = 0, at = 0, run = 0;
  for (const ch of q) {
    const found = hay.indexOf(ch, at);
    if (found < 0) { return null; }
    run = found === at ? run + 1 : 1;
    score += run * 2 + (found >= nameStart ? 3 : 0) + (found === nameStart ? 5 : 0);
    at = found + 1;
  }
  // Shorter paths win ties.
  return score - path.length / 1000;
}
