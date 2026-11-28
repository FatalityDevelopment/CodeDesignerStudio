// The editor area's live state and the actions features call (openEditor, closeEditor, ...). Open tabs are kept
// per user, so a reload reopens them, as VS Code restores its editors.
//
// Closing goes through a guard: an editor with unsaved changes that would leave every group asks "Save / Don't
// Save / Cancel" first, saving or reverting through its editor type.

import { effect, signal } from '../base/signals';
import { loadJson, saveJson } from '../base/storage';
import { editorType } from '../platform/contributions';
import { showMessageBox } from '../platform/dialogs';
import * as model from './editors';
import type { EditorInput, EditorState, EditorTab, OpenOptions } from './editors';

function restore(): EditorState {
  const saved = loadJson<EditorState>('editors', model.initialEditorState());
  const valid = Array.isArray(saved.groups) && saved.groups.length > 0 && saved.sizes?.length === saved.groups.length;
  if (!valid) { return model.initialEditorState(); }
  // Unsaved changes do not survive a reload, so no tab comes back dirty.
  return { ...saved, groups: saved.groups.map(g => ({ ...g, tabs: g.tabs.map(t => ({ ...t, dirty: false })) })) };
}

export const editors = signal<EditorState>(restore());

effect(() => {
  // Untitled editors have nothing to reopen.
  const s = editors();
  saveJson('editors', s.groups.some(g => g.tabs.some(t => t.input.resource.startsWith('untitled:')))
    ? model.allTabs(s).filter(({ tab }) => tab.input.resource.startsWith('untitled:'))
      .reduce((acc, { group, tab }) => model.closeEditor(acc, group.id, tab.key), s)
    : s);
});

const apply = (fn: (s: EditorState) => EditorState) => editors.update(fn);

/** Asks about each dirty editor a close would remove; false stops the close. */
async function confirmClose(tabs: EditorTab[]): Promise<boolean> {
  for (const tab of tabs.filter(t => t.dirty)) {
    const type = editorType(tab.input.typeId);
    const choice = await showMessageBox({
      type: 'warning',
      message: `Do you want to save the changes you made to ${tab.input.title}?`,
      detail: "Your changes will be lost if you don't save them.",
      buttons: ['Save', "Don't Save", 'Cancel'],
      cancelId: 2,
    });
    if (choice === 2) { return false; }
    if (choice === 0) {
      if (type?.save && !(await type.save(tab.input))) { return false; }
    } else {
      await type?.revert?.(tab.input);
    }
  }
  return true;
}

/** Applies a closing change once every dirty editor it removes is saved or given up. */
async function guarded(fn: (s: EditorState) => EditorState): Promise<boolean> {
  const closing = model.closedTabs(editors(), fn(editors()));
  if (closing.some(t => t.dirty) && !(await confirmClose(closing))) { return false; }
  apply(fn);
  return true;
}

export function openEditor(input: EditorInput, options?: OpenOptions): void { apply(s => model.openEditor(s, input, options)); }
export function activateEditor(groupId: number, key: string): void { apply(s => model.activateEditor(s, groupId, key)); }
export function activateGroup(groupId: number): void { apply(s => model.activateGroup(s, groupId)); }
export function pinEditor(groupId: number, key: string): void { apply(s => model.pinEditor(s, groupId, key)); }
export function setDirtyByKey(key: string, dirty: boolean): void { apply(s => model.setDirtyByKey(s, key, dirty)); }
export function replaceInput(key: string, input: EditorInput): void { apply(s => model.replaceInput(s, key, input)); }
export function splitGroup(groupId: number): void { apply(s => model.splitGroup(s, groupId)); }
export function moveEditor(from: number, key: string, to: number, index?: number): void { apply(s => model.moveEditor(s, from, key, to, index)); }
export function resizeGroups(index: number, ratio: number): void { apply(s => model.resizeGroups(s, index, ratio)); }
export function cycleEditor(delta: 1 | -1): void { apply(s => model.cycleEditor(s, delta)); }

export function closeEditor(groupId: number, key: string): Promise<boolean> { return guarded(s => model.closeEditor(s, groupId, key)); }
export function closeOtherEditors(groupId: number, key: string): Promise<boolean> { return guarded(s => model.closeOtherEditors(s, groupId, key)); }
export function closeEditorsToTheRight(groupId: number, key: string): Promise<boolean> { return guarded(s => model.closeEditorsToTheRight(s, groupId, key)); }
export function closeGroupEditors(groupId: number): Promise<boolean> { return guarded(s => model.closeGroupEditors(s, groupId)); }
export function closeAllEditors(): Promise<boolean> { return guarded(model.closeAllEditors); }

/** Closes every tab showing `key` without asking (the file was deleted, or its changes were already handled). */
export function closeEditorsShowing(key: string): void {
  apply(s => s.groups.reduce((acc, g) => model.closeEditor(acc, g.id, key), s));
}

export async function closeActiveEditor(): Promise<void> {
  const s = editors();
  const group = model.activeGroup(s);
  if (group.activeKey) { await closeEditor(group.id, group.activeKey); }
  else if (s.groups.length > 1) { apply(state => model.removeGroup(state, group.id)); }
}

export function activeInput(): EditorInput | undefined {
  return model.activeTab(editors())?.input;
}

export function hasActiveEditor(): boolean {
  return !!model.activeTab(editors());
}

export function hasDirtyEditors(): boolean {
  return model.allTabs(editors()).some(({ tab }) => tab.dirty);
}

/** Every distinct input open in any group. */
export function openInputs(): EditorInput[] {
  const seen = new Map<string, EditorInput>();
  for (const { tab } of model.allTabs(editors())) { seen.set(tab.key, tab.input); }
  return [...seen.values()];
}
