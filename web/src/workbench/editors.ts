// The editor area's model: groups side by side, each with tabs, as in VS Code. Every operation is a pure function
// from one state to the next (tested in editors.test.ts); the workbench keeps the current state in a signal.
//
// VS Code's rules, followed here:
// - an editor is identified by its input's type and resource; opening one already open in the group activates it;
// - a preview editor (italic tab) is replaced by the next preview opened in its group; editing, double-clicking its
//   tab or opening it pinned keeps it;
// - closing the active editor activates the one used most recently before it;
// - a group left empty closes unless it is the last one.

export interface EditorInput {
  /** Which registered editor type renders it. */
  typeId: string;
  /** What it shows, unique within the type: a memory region, a file path, `welcome`. */
  resource: string;
  title: string;
  /** Codicon on the tab. */
  icon?: string;
  /** Tooltip and breadcrumbs, e.g. `EE RAM › 0x00100000`. */
  description?: string;
  /** Anything the editor needs to open (kept with the tab). */
  options?: Record<string, unknown>;
}

export interface EditorTab {
  key: string;
  input: EditorInput;
  preview: boolean;
  dirty: boolean;
}

export interface EditorGroup {
  id: number;
  tabs: EditorTab[];
  activeKey: string | null;
  /** Keys, most recently active first. */
  mru: string[];
}

export interface EditorState {
  groups: EditorGroup[];
  activeGroupId: number;
  nextGroupId: number;
  /** Relative widths of the groups (same order), summing to 1. */
  sizes: number[];
}

export function editorKey(input: Pick<EditorInput, 'typeId' | 'resource'>): string {
  return `${input.typeId}:${input.resource}`;
}

export function initialEditorState(): EditorState {
  return { groups: [{ id: 1, tabs: [], activeKey: null, mru: [] }], activeGroupId: 1, nextGroupId: 2, sizes: [1] };
}

export function activeGroup(state: EditorState): EditorGroup {
  return state.groups.find(g => g.id === state.activeGroupId) ?? state.groups[0];
}

export function activeTab(state: EditorState): EditorTab | undefined {
  const group = activeGroup(state);
  return group.tabs.find(t => t.key === group.activeKey);
}

function withGroup(state: EditorState, id: number, fn: (g: EditorGroup) => EditorGroup): EditorState {
  return { ...state, groups: state.groups.map(g => (g.id === id ? fn(g) : g)) };
}

function touch(mru: string[], key: string): string[] {
  return [key, ...mru.filter(k => k !== key)];
}

export interface OpenOptions {
  /** Open as a preview (replaced by the next preview). Default false. */
  preview?: boolean;
  /** Which group; default the active one. 'side' opens beside it (creating a group to its right). */
  group?: number | 'side';
  /** Leave the group's active editor unchanged (open in the background). */
  background?: boolean;
}

export function openEditor(state: EditorState, input: EditorInput, options: OpenOptions = {}): EditorState {
  let s = state;
  let groupId: number;
  if (options.group === 'side') {
    const right = s.groups[s.groups.findIndex(g => g.id === s.activeGroupId) + 1];
    if (right) { groupId = right.id; } else { s = addGroup(s, s.activeGroupId); groupId = s.nextGroupId - 1; }
  } else {
    groupId = options.group ?? s.activeGroupId;
  }
  const key = editorKey(input);
  s = withGroup(s, groupId, g => {
    let tabs = g.tabs;
    const existing = tabs.find(t => t.key === key);
    if (existing) {
      // Opening it pinned keeps a preview.
      if (!options.preview && existing.preview) {
        tabs = tabs.map(t => (t.key === key ? { ...t, preview: false } : t));
      }
    } else {
      const tab: EditorTab = { key, input, preview: !!options.preview, dirty: false };
      const previewAt = options.preview ? tabs.findIndex(t => t.preview) : -1;
      if (previewAt >= 0) {
        // The new preview takes the old one's place.
        const replaced = tabs[previewAt].key;
        tabs = tabs.map((t, i) => (i === previewAt ? tab : t));
        g = { ...g, mru: g.mru.filter(k => k !== replaced) };
        if (g.activeKey === replaced) { g = { ...g, activeKey: key }; }
      } else {
        // After the active tab, as VS Code does.
        const at = g.activeKey ? tabs.findIndex(t => t.key === g.activeKey) + 1 : tabs.length;
        tabs = [...tabs.slice(0, at), tab, ...tabs.slice(at)];
      }
    }
    if (options.background && g.activeKey) { return { ...g, tabs, mru: [...g.mru.filter(k => k !== key), key] }; }
    return { ...g, tabs, activeKey: key, mru: touch(g.mru, key) };
  });
  return options.background ? s : { ...s, activeGroupId: groupId };
}

export function activateEditor(state: EditorState, groupId: number, key: string): EditorState {
  const s = withGroup(state, groupId, g => (g.tabs.some(t => t.key === key) ? { ...g, activeKey: key, mru: touch(g.mru, key) } : g));
  return { ...s, activeGroupId: groupId };
}

export function activateGroup(state: EditorState, groupId: number): EditorState {
  return state.groups.some(g => g.id === groupId) ? { ...state, activeGroupId: groupId } : state;
}

export function pinEditor(state: EditorState, groupId: number, key: string): EditorState {
  return withGroup(state, groupId, g => ({ ...g, tabs: g.tabs.map(t => (t.key === key ? { ...t, preview: false } : t)) }));
}

/** Marks an editor dirty (a dirty preview is kept, as in VS Code). */
export function setDirty(state: EditorState, groupId: number, key: string, dirty: boolean): EditorState {
  return withGroup(state, groupId, g => ({
    ...g, tabs: g.tabs.map(t => (t.key === key ? { ...t, dirty, preview: dirty ? false : t.preview } : t)),
  }));
}

export function closeEditor(state: EditorState, groupId: number, key: string): EditorState {
  return closeEditors(state, groupId, k => k === key);
}

export function closeOtherEditors(state: EditorState, groupId: number, key: string): EditorState {
  return closeEditors(state, groupId, k => k !== key);
}

export function closeEditorsToTheRight(state: EditorState, groupId: number, key: string): EditorState {
  const group = state.groups.find(g => g.id === groupId);
  const at = group ? group.tabs.findIndex(t => t.key === key) : -1;
  if (!group || at < 0) { return state; }
  const right = new Set(group.tabs.slice(at + 1).map(t => t.key));
  return closeEditors(state, groupId, k => right.has(k));
}

export function closeGroupEditors(state: EditorState, groupId: number): EditorState {
  return closeEditors(state, groupId, () => true);
}

export function closeAllEditors(state: EditorState): EditorState {
  return state.groups.reduce((s, g) => closeGroupEditors(s, g.id), state);
}

function closeEditors(state: EditorState, groupId: number, which: (key: string) => boolean): EditorState {
  const group = state.groups.find(g => g.id === groupId);
  if (!group) { return state; }
  const tabs = group.tabs.filter(t => !which(t.key));
  if (tabs.length === group.tabs.length) { return state; }
  const mru = group.mru.filter(k => tabs.some(t => t.key === k));
  const activeKey = group.activeKey && tabs.some(t => t.key === group.activeKey) ? group.activeKey : (mru[0] ?? null);
  const s = withGroup(state, groupId, g => ({ ...g, tabs, mru, activeKey }));
  return tabs.length === 0 && s.groups.length > 1 ? removeGroup(s, groupId) : s;
}

/** A new empty group to the right of `afterId`, taking half its width. */
export function addGroup(state: EditorState, afterId: number): EditorState {
  const at = state.groups.findIndex(g => g.id === afterId);
  const id = state.nextGroupId;
  const half = state.sizes[at] / 2;
  const sizes = [...state.sizes.slice(0, at), half, half, ...state.sizes.slice(at + 1)];
  const groups = [...state.groups.slice(0, at + 1), { id, tabs: [], activeKey: null, mru: [] }, ...state.groups.slice(at + 1)];
  return { ...state, groups, sizes, nextGroupId: id + 1, activeGroupId: id };
}

export function removeGroup(state: EditorState, groupId: number): EditorState {
  if (state.groups.length === 1) { return state; }
  const at = state.groups.findIndex(g => g.id === groupId);
  if (at < 0) { return state; }
  const groups = state.groups.filter(g => g.id !== groupId);
  // Its width goes to the neighbour that takes its place.
  const neighbour = Math.min(at, groups.length - 1);
  const sizes = state.sizes.filter((_, i) => i !== at);
  sizes[neighbour] += state.sizes[at];
  const activeGroupId = state.activeGroupId === groupId ? groups[neighbour].id : state.activeGroupId;
  return { ...state, groups, sizes, activeGroupId };
}

/** Split: the group's active editor opens again in a new group to its right. */
export function splitGroup(state: EditorState, groupId: number): EditorState {
  const group = state.groups.find(g => g.id === groupId);
  const tab = group?.tabs.find(t => t.key === group.activeKey);
  const s = addGroup(state, groupId);
  return tab ? openEditor(s, tab.input, { group: s.nextGroupId - 1 }) : s;
}

/** Moves a tab within its group or into another group (drag and drop), at `index` (end by default). */
export function moveEditor(state: EditorState, fromGroupId: number, key: string, toGroupId: number, index?: number): EditorState {
  const from = state.groups.find(g => g.id === fromGroupId);
  const tab = from?.tabs.find(t => t.key === key);
  if (!from || !tab || !state.groups.some(g => g.id === toGroupId)) { return state; }
  if (fromGroupId === toGroupId) {
    return withGroup(state, fromGroupId, g => {
      const rest = g.tabs.filter(t => t.key !== key);
      const at = Math.max(0, Math.min(index ?? rest.length, rest.length));
      return { ...g, tabs: [...rest.slice(0, at), tab, ...rest.slice(at)] };
    });
  }
  let s = withGroup(state, toGroupId, g => {
    const rest = g.tabs.filter(t => t.key !== key);
    const at = Math.max(0, Math.min(index ?? rest.length, rest.length));
    return { ...g, tabs: [...rest.slice(0, at), { ...tab, preview: false }, ...rest.slice(at)], activeKey: key, mru: touch(g.mru, key) };
  });
  s = { ...closeEditor(s, fromGroupId, key), activeGroupId: toGroupId };
  return s;
}

/** Resizes the sash between group `index` and the next one to `ratio` of their combined width. */
export function resizeGroups(state: EditorState, index: number, ratio: number): EditorState {
  if (index < 0 || index + 1 >= state.sizes.length) { return state; }
  const pair = state.sizes[index] + state.sizes[index + 1];
  const min = Math.min(0.1, pair / 2);
  const left = Math.max(min, Math.min(pair - min, ratio * pair));
  const sizes = [...state.sizes];
  sizes[index] = left;
  sizes[index + 1] = pair - left;
  return { ...state, sizes };
}

/** The next or previous tab in the active group, wrapping. */
export function cycleEditor(state: EditorState, delta: 1 | -1): EditorState {
  const group = activeGroup(state);
  if (group.tabs.length < 2) { return state; }
  const at = group.tabs.findIndex(t => t.key === group.activeKey);
  const next = group.tabs[(at + delta + group.tabs.length) % group.tabs.length];
  return activateEditor(state, group.id, next.key);
}

/** Every tab showing `key`, in any group, shows `input` instead (Save As of an untitled file). */
export function replaceInput(state: EditorState, key: string, input: EditorInput): EditorState {
  const next = editorKey(input);
  return {
    ...state,
    groups: state.groups.map(g => {
      if (!g.tabs.some(t => t.key === key)) { return g; }
      // If the group already has the new one, the old tab just goes.
      const tabs = g.tabs.some(t => t.key === next)
        ? g.tabs.filter(t => t.key !== key)
        : g.tabs.map(t => (t.key === key ? { ...t, key: next, input, dirty: false } : t));
      const swap = (k: string) => (k === key ? next : k);
      return { ...g, tabs, activeKey: g.activeKey && swap(g.activeKey), mru: [...new Set(g.mru.map(swap))] };
    }),
  };
}

/** Marks every tab showing `key` dirty or clean. */
export function setDirtyByKey(state: EditorState, key: string, dirty: boolean): EditorState {
  let changed = false;
  const groups = state.groups.map(g => {
    if (!g.tabs.some(t => t.key === key && t.dirty !== dirty)) { return g; }
    changed = true;
    return { ...g, tabs: g.tabs.map(t => (t.key === key ? { ...t, dirty, preview: dirty ? false : t.preview } : t)) };
  });
  return changed ? { ...state, groups } : state;
}

/** Tabs present before and in no group after: what a close removes for good. */
export function closedTabs(before: EditorState, after: EditorState): EditorTab[] {
  const remaining = new Set(allTabs(after).map(({ tab }) => tab.key));
  const seen = new Set<string>();
  return allTabs(before).map(({ tab }) => tab).filter(t => !remaining.has(t.key) && !seen.has(t.key) && seen.add(t.key));
}

export function allTabs(state: EditorState): Array<{ group: EditorGroup; tab: EditorTab }> {
  return state.groups.flatMap(group => group.tabs.map(tab => ({ group, tab })));
}
