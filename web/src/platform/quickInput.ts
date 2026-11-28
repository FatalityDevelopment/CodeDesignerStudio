// The quick input at the top of the window: the command palette (`>`), quick open (open editors and anything a
// feature offers), and pick lists features ask for (showQuickPick), as VS Code's.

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
}

/** Something quick open lists (without a prefix), e.g. the memory regions to open. */
export interface QuickOpenProvider {
  id: string;
  items: () => Array<QuickPickItem & { run: () => void }>;
}

export interface QuickInputRequest {
  /** 'commands' and 'open' are the built-in modes; 'pick' shows `items`. */
  mode: 'commands' | 'open' | 'pick';
  value: string;
  placeholder?: string;
  items?: QuickPickItem[];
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
  quickInput.set({ mode: 'commands', value });
}

export function showQuickOpen(value = ''): void {
  quickInput.set({ mode: 'open', value });
}

/** Asks the user to pick one item; undefined when they cancel. */
export function showQuickPick(items: QuickPickItem[], placeholder?: string): Promise<QuickPickItem | undefined> {
  return new Promise(resolve => {
    quickInput()?.resolve?.(undefined);
    quickInput.set({ mode: 'pick', value: '', placeholder, items, resolve });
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
