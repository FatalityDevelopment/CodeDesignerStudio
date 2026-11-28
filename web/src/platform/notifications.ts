// Notifications, as VS Code's: toasts at the bottom right that stay in the notification centre (the bell in the
// status bar) until cleared. Info toasts hide themselves after a while; warnings and errors stay until closed.

import { signal } from '../base/signals';

export type Severity = 'info' | 'warning' | 'error';

export interface NotificationAction {
  label: string;
  run: () => void;
}

export interface Notification {
  id: number;
  severity: Severity;
  message: string;
  source?: string;
  actions?: NotificationAction[];
  /** Showing as a toast (otherwise only in the centre). */
  toast: boolean;
}

export const notifications = signal<Notification[]>([]);
export const centerOpen = signal(false);
/** Do Not Disturb: no toasts, errors aside. */
export const doNotDisturb = signal(false);

const TOAST_MS = 10_000;
let nextId = 1;

export function notify(severity: Severity, message: string, options: { source?: string; actions?: NotificationAction[] } = {}): number {
  const id = nextId++;
  const toast = !centerOpen() && (!doNotDisturb() || severity === 'error');
  notifications.update(list => [...list, { id, severity, message, toast, ...options }]);
  if (severity === 'info' && !options.actions?.length) {
    setTimeout(() => hideToast(id), TOAST_MS);
  }
  return id;
}

export const info = (message: string, options?: Parameters<typeof notify>[2]) => notify('info', message, options);
export const warn = (message: string, options?: Parameters<typeof notify>[2]) => notify('warning', message, options);
export const error = (message: string, options?: Parameters<typeof notify>[2]) => notify('error', message, options);

export function hideToast(id: number): void {
  notifications.update(list => list.map(n => (n.id === id ? { ...n, toast: false } : n)));
}

export function dismiss(id: number): void {
  notifications.update(list => list.filter(n => n.id !== id));
}

export function clearAll(): void {
  notifications.set([]);
}

export function toggleCenter(): void {
  const open = !centerOpen();
  centerOpen.set(open);
  if (open) { notifications.update(list => list.map(n => ({ ...n, toast: false }))); }
}
