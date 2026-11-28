// The workbench layout: which parts show and how big they are. Kept per user (localStorage) so the window comes
// back as it was left.

import { effect, signal } from '../base/signals';
import { loadJson, saveJson } from '../base/storage';

export interface LayoutState {
  sideBarVisible: boolean;
  sideBarWidth: number;
  /** The side bar's view container (an activity-bar entry). */
  sideBarContainer: string | null;
  panelVisible: boolean;
  panelHeight: number;
  panelMaximized: boolean;
  panelContainer: string | null;
  /** The secondary side bar (right), where the chat lives, as in VS Code. */
  auxiliaryBarVisible: boolean;
  auxiliaryBarWidth: number;
  auxiliaryBarContainer: string | null;
  /** Views the user collapsed (true) or expanded (false); others follow their view's default. */
  collapsedViews: Record<string, boolean>;
}

export const SIDEBAR_MIN = 170;
export const PANEL_MIN = 100;

export const DEFAULT_LAYOUT: LayoutState = {
  sideBarVisible: true,
  sideBarWidth: 300,
  sideBarContainer: null,
  panelVisible: true,
  panelHeight: 240,
  panelMaximized: false,
  panelContainer: null,
  auxiliaryBarVisible: false,
  auxiliaryBarWidth: 380,
  auxiliaryBarContainer: null,
  collapsedViews: {},
};

/** Keeps a part's size between its minimum and what leaves the editor area room (`available` px). */
export function clampSize(size: number, min: number, available: number, keepForEditor = 220): number {
  const max = Math.max(min, available - keepForEditor);
  return Math.round(Math.max(min, Math.min(max, size)));
}

export const layout = signal<LayoutState>(loadJson('layout', DEFAULT_LAYOUT));

effect(() => saveJson('layout', layout()));

export function updateLayout(patch: Partial<LayoutState>): void {
  layout.update(l => ({ ...l, ...patch }));
}

/** Activity-bar click: show that container, or hide the side bar when it is the one showing (as VS Code does). */
export function toggleSideBarContainer(id: string): void {
  const l = layout();
  if (l.sideBarVisible && l.sideBarContainer === id) { updateLayout({ sideBarVisible: false }); }
  else { updateLayout({ sideBarVisible: true, sideBarContainer: id }); }
}

/** Shows a secondary side bar container (the chat). */
export function showAuxiliaryContainer(id: string): void {
  updateLayout({ auxiliaryBarVisible: true, auxiliaryBarContainer: id });
}

export function showPanelContainer(id: string): void {
  updateLayout({ panelVisible: true, panelContainer: id });
}

export function isViewCollapsed(id: string, byDefault = false): boolean {
  return layout().collapsedViews[id] ?? byDefault;
}

export function setViewCollapsed(id: string, collapsed: boolean): void {
  updateLayout({ collapsedViews: { ...layout().collapsedViews, [id]: collapsed } });
}

export function resetLayout(): void {
  layout.set(DEFAULT_LAYOUT);
}
