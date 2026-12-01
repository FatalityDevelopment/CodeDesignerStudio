// Contribution points: how a feature puts itself into the workbench, after VS Code's `contributes` section.
// - view containers: an activity-bar entry (side bar) or a panel tab, holding views;
// - views: a pane inside a container (the memory regions list, the output);
// - editor types: what an editor tab shows for a given input;
// - menu items: entries in the title bar's menus;
// - status bar items.
// The workbench only renders what is registered, so moving a Code Designer feature over is registering it here.

import type { ReactNode } from 'react';
import { signal, type WritableSignal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';
import type { EditorInput } from '../workbench/editors';

export type ContainerLocation = 'sidebar' | 'panel' | 'auxiliarybar';

export interface ViewContainer {
  id: string;
  title: string;
  /** Codicon of the activity-bar button (side bar containers). */
  icon: string;
  location: ContainerLocation;
  order: number;
}

export interface View {
  id: string;
  containerId: string;
  name: string;
  order: number;
  render: () => ReactNode;
  /** Starts collapsed in its container. */
  collapsed?: boolean;
  /** Buttons in the pane header while it is expanded. */
  actions?: ViewAction[];
  /** Controls before the actions in a panel's title (the Output channel picker). */
  titleControls?: () => ReactNode;
}

export interface ViewAction {
  command: string;
  icon: string;
  title: string;
}

export interface EditorType {
  /** Matches EditorInput.typeId. */
  typeId: string;
  /** `groupId` lets an editor keep per-group view state (scroll, cursor). */
  render: (input: EditorInput, groupId: number) => ReactNode;
  /** Saves a dirty editor; false when the user cancelled (closing then stops). */
  save?: (input: EditorInput) => Promise<boolean>;
  /** Drops a dirty editor's changes. */
  revert?: (input: EditorInput) => Promise<void>;
}

/** A button in the editor group's title for editors it applies to (Open Preview to the Side, ...). */
export interface EditorTitleAction {
  command: string;
  icon: string;
  title: string;
  when: (input: EditorInput) => boolean;
  order: number;
}

/** The title bar's menus, in order. */
export const MENUS = ['file', 'edit', 'selection', 'view', 'go', 'run', 'terminal', 'help'] as const;
export type MenuId = typeof MENUS[number];

export interface MenuItem {
  menu: MenuId;
  command: string;
  /** Menu text; defaults to the command's title. */
  title?: string;
  /** Items are grouped (separated) by group, groups and items sorted by these. */
  group: string;
  order: number;
  /** A toggle: shows a check mark while this is true. */
  checked?: () => boolean;
}

export interface StatusItem {
  id: string;
  alignment: 'left' | 'right';
  /** Higher sits further left, on either side (as in VS Code). */
  priority: number;
  text: () => string;
  icon?: () => string | undefined;
  tooltip?: () => string;
  command?: string;
  /** Rendered with the prominent (remote indicator) colours. */
  prominent?: boolean;
  visible?: () => boolean;
}

function registry<T>(): { items: WritableSignal<T[]>; add: (item: T) => Disposable } {
  const items = signal<T[]>([]);
  return {
    items,
    add: item => {
      items.update(list => [...list, item]);
      return toDisposable(() => items.update(list => list.filter(i => i !== item)));
    },
  };
}

const containers = registry<ViewContainer>();
const views = registry<View>();
const editorTypes = registry<EditorType>();
const menuItems = registry<MenuItem>();
const statusItems = registry<StatusItem>();
const editorTitleActions = registry<EditorTitleAction>();
const activityActions = registry<ActivityAction>();

/**
 * An editor a kind of file opens in instead of the text editor (a console workspace opens in its own view).
 * The text editor stays reachable through `fileInput`.
 */
export interface FileEditor {
  id: string;
  matches: (path: string) => boolean;
  input: (path: string) => EditorInput;
  /** Folders of a matching name open in it too (PCSX2's folder memory cards). */
  folders?: boolean;
}
const fileEditors = registry<FileEditor>();

/** A button at the bottom of the activity bar (Accounts, ...). */
export interface ActivityAction {
  id: string;
  icon: string;
  title: string;
  command: string;
  order: number;
}

export const registerActivityAction = activityActions.add;

export function activityBarActions(): ActivityAction[] {
  return [...activityActions.items()].sort((a, b) => a.order - b.order);
}

export const registerEditorTitleAction = editorTitleActions.add;

export function titleActionsFor(input: EditorInput): EditorTitleAction[] {
  return editorTitleActions.items().filter(a => a.when(input)).sort((a, b) => a.order - b.order);
}

export const registerViewContainer = containers.add;
export const registerView = views.add;
export const registerEditorType = editorTypes.add;
export const registerMenuItem = menuItems.add;
export const registerStatusItem = statusItems.add;
export const registerFileEditor = fileEditors.add;

/** The editor a file opens in, when a feature registered one for it. */
export function fileEditorFor(path: string): FileEditor | undefined {
  return fileEditors.items().find(e => e.matches(path));
}

/** The editor a folder opens in, when one takes folders of its name. */
export function folderEditorFor(path: string): FileEditor | undefined {
  return fileEditors.items().find(e => e.folders && e.matches(path));
}

export function viewContainers(location: ContainerLocation): ViewContainer[] {
  return containers.items().filter(c => c.location === location).sort((a, b) => a.order - b.order);
}

export function viewContainer(id: string): ViewContainer | undefined {
  return containers.items().find(c => c.id === id);
}

export function viewsIn(containerId: string): View[] {
  return views.items().filter(v => v.containerId === containerId).sort((a, b) => a.order - b.order);
}

export function editorType(typeId: string): EditorType | undefined {
  return editorTypes.items().find(e => e.typeId === typeId);
}

/** A menu's items in groups, each group and the items in it sorted. */
export function menuGroups(menu: MenuId): MenuItem[][] {
  const groups = new Map<string, MenuItem[]>();
  for (const item of menuItems.items().filter(i => i.menu === menu)) {
    groups.set(item.group, [...(groups.get(item.group) ?? []), item]);
  }
  return [...groups.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([, items]) => items.sort((a, b) => a.order - b.order));
}

export function statusBarItems(alignment: 'left' | 'right'): StatusItem[] {
  return statusItems.items()
    .filter(i => i.alignment === alignment && (!i.visible || i.visible()))
    .sort((a, b) => b.priority - a.priority);
}
