// Context menus (right-click on a tab, a view item...): one menu at a time, at the pointer.

import { signal } from '../base/signals';

export interface MenuEntry {
  label: string;
  run?: () => void;
  keybinding?: string;
  disabled?: boolean;
  checked?: boolean;
}

/** A menu is entries with null as a separator. */
export type MenuEntries = Array<MenuEntry | null>;

export interface OpenMenu {
  x: number;
  y: number;
  entries: MenuEntries;
}

export const contextMenu = signal<OpenMenu | null>(null);

export function showContextMenu(event: { clientX: number; clientY: number; preventDefault(): void }, entries: MenuEntries): void {
  event.preventDefault();
  contextMenu.set({ x: event.clientX, y: event.clientY, entries });
}

export function closeContextMenu(): void {
  contextMenu.set(null);
}
