// Modal message boxes, as VS Code's custom dialogs: "Do you want to save the changes...?" with Save / Don't
// Save / Cancel. One at a time; a second waits for the first.

import { signal } from '../base/signals';

export interface MessageBoxOptions {
  message: string;
  detail?: string;
  type?: 'info' | 'warning' | 'error' | 'question';
  /** The first is the default (Enter); the order is as shown. */
  buttons: string[];
  /** The button Escape and the close box choose. */
  cancelId: number;
}

export interface DialogRequest extends MessageBoxOptions {
  resolve: (button: number) => void;
}

export const dialog = signal<DialogRequest | null>(null);

let queue: Promise<unknown> = Promise.resolve();

/** Shows a modal message box; resolves with the index of the button chosen. */
export function showMessageBox(options: MessageBoxOptions): Promise<number> {
  const shown = queue.then(() => new Promise<number>(resolve => {
    dialog.set({ ...options, resolve: button => { dialog.set(null); resolve(button); } });
  }));
  queue = shown.catch(() => {});
  return shown;
}

export async function confirm(message: string, detail: string | undefined, action: string): Promise<boolean> {
  return (await showMessageBox({ message, detail, type: 'warning', buttons: [action, 'Cancel'], cancelId: 1 })) === 0;
}
