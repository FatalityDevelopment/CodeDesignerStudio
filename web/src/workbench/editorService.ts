// The editor area's live state and the actions features call (openEditor, closeEditor, ...). Open tabs are kept
// per user, so a reload reopens them, as VS Code restores its editors.

import { effect, signal } from '../base/signals';
import { loadJson, saveJson } from '../base/storage';
import * as model from './editors';
import type { EditorInput, EditorState, OpenOptions } from './editors';

function restore(): EditorState {
  const saved = loadJson<EditorState>('editors', model.initialEditorState());
  const valid = Array.isArray(saved.groups) && saved.groups.length > 0 && saved.sizes?.length === saved.groups.length;
  return valid ? saved : model.initialEditorState();
}

export const editors = signal<EditorState>(restore());

effect(() => saveJson('editors', editors()));

const apply = (fn: (s: EditorState) => EditorState) => editors.update(fn);

export function openEditor(input: EditorInput, options?: OpenOptions): void { apply(s => model.openEditor(s, input, options)); }
export function activateEditor(groupId: number, key: string): void { apply(s => model.activateEditor(s, groupId, key)); }
export function activateGroup(groupId: number): void { apply(s => model.activateGroup(s, groupId)); }
export function pinEditor(groupId: number, key: string): void { apply(s => model.pinEditor(s, groupId, key)); }
export function setDirty(groupId: number, key: string, dirty: boolean): void { apply(s => model.setDirty(s, groupId, key, dirty)); }
export function closeEditor(groupId: number, key: string): void { apply(s => model.closeEditor(s, groupId, key)); }
export function closeOtherEditors(groupId: number, key: string): void { apply(s => model.closeOtherEditors(s, groupId, key)); }
export function closeEditorsToTheRight(groupId: number, key: string): void { apply(s => model.closeEditorsToTheRight(s, groupId, key)); }
export function closeGroupEditors(groupId: number): void { apply(s => model.closeGroupEditors(s, groupId)); }
export function closeAllEditors(): void { apply(model.closeAllEditors); }
export function splitGroup(groupId: number): void { apply(s => model.splitGroup(s, groupId)); }
export function moveEditor(from: number, key: string, to: number, index?: number): void { apply(s => model.moveEditor(s, from, key, to, index)); }
export function resizeGroups(index: number, ratio: number): void { apply(s => model.resizeGroups(s, index, ratio)); }
export function cycleEditor(delta: 1 | -1): void { apply(s => model.cycleEditor(s, delta)); }

export function closeActiveEditor(): void {
  const s = editors();
  const group = model.activeGroup(s);
  if (group.activeKey) { closeEditor(group.id, group.activeKey); }
  else if (s.groups.length > 1) { apply(state => model.removeGroup(state, group.id)); }
}

export function hasActiveEditor(): boolean {
  return !!model.activeTab(editors());
}
