import { describe, expect, it } from 'vitest';
import {
  activeTab, closeEditor, closeEditorsToTheRight, closeOtherEditors, cycleEditor, editorKey, initialEditorState,
  moveEditor, openEditor, resizeGroups, setDirty, splitGroup, type EditorInput, type EditorState,
} from './editors';

const input = (resource: string): EditorInput => ({ typeId: 'memory', resource, title: resource });
const titles = (s: EditorState, group = 0) => s.groups[group].tabs.map(t => t.input.title);
const open = (...names: string[]) => names.reduce((s, n) => openEditor(s, input(n)), initialEditorState());

describe('opening editors', () => {
  it('adds a tab after the active one and activates it', () => {
    let s = open('a', 'b');
    s = openEditor(s, input('c'));
    expect(titles(s)).toEqual(['a', 'b', 'c']);
    s = openEditor({ ...s, groups: [{ ...s.groups[0], activeKey: editorKey(input('a')) }] }, input('d'));
    expect(titles(s)).toEqual(['a', 'd', 'b', 'c']);
    expect(activeTab(s)?.input.title).toBe('d');
  });

  it('activates an editor that is already open instead of adding another', () => {
    let s = open('a', 'b');
    s = openEditor(s, input('a'));
    expect(titles(s)).toEqual(['a', 'b']);
    expect(activeTab(s)?.input.title).toBe('a');
  });

  it('replaces the preview with the next preview, in its place', () => {
    let s = open('a');
    s = openEditor(s, input('p1'), { preview: true });
    s = openEditor(s, input('b'));
    s = openEditor(s, input('p2'), { preview: true });
    expect(titles(s)).toEqual(['a', 'p2', 'b']);
    expect(s.groups[0].tabs.filter(t => t.preview)).toHaveLength(1);
  });

  it('keeps a preview opened again pinned, or made dirty', () => {
    let s = openEditor(initialEditorState(), input('p'), { preview: true });
    s = openEditor(s, input('p'));
    expect(s.groups[0].tabs[0].preview).toBe(false);
    s = openEditor(s, input('q'), { preview: true });
    s = setDirty(s, s.activeGroupId, editorKey(input('q')), true);
    s = openEditor(s, input('r'), { preview: true });
    expect(titles(s)).toEqual(['p', 'q', 'r']);
  });

  it('opens beside the active group, creating one', () => {
    let s = open('a');
    s = openEditor(s, input('b'), { group: 'side' });
    expect(s.groups).toHaveLength(2);
    expect(titles(s, 1)).toEqual(['b']);
    expect(s.activeGroupId).toBe(s.groups[1].id);
    expect(s.sizes).toEqual([0.5, 0.5]);
  });
});

describe('closing editors', () => {
  it('activates the most recently used editor', () => {
    let s = open('a', 'b', 'c');
    s = openEditor(s, input('a'));
    s = closeEditor(s, s.activeGroupId, editorKey(input('a')));
    expect(activeTab(s)?.input.title).toBe('c');
  });

  it('closes others and to the right', () => {
    const s = open('a', 'b', 'c', 'd');
    expect(titles(closeOtherEditors(s, 1, editorKey(input('b'))))).toEqual(['b']);
    expect(titles(closeEditorsToTheRight(s, 1, editorKey(input('b'))))).toEqual(['a', 'b']);
  });

  it('removes an emptied group but never the last one, giving its width to its neighbour', () => {
    let s = splitGroup(open('a'), 1);
    expect(s.groups).toHaveLength(2);
    s = closeEditor(s, s.groups[1].id, editorKey(input('a')));
    expect(s.groups).toHaveLength(1);
    expect(s.sizes).toEqual([1]);
    s = closeEditor(s, s.groups[0].id, editorKey(input('a')));
    expect(s.groups).toHaveLength(1);
    expect(s.groups[0].tabs).toHaveLength(0);
  });
});

describe('moving and resizing', () => {
  it('reorders within a group', () => {
    const s = moveEditor(open('a', 'b', 'c'), 1, editorKey(input('c')), 1, 0);
    expect(titles(s)).toEqual(['c', 'a', 'b']);
  });

  it('moves into another group and pins it', () => {
    let s = splitGroup(open('a', 'b'), 1);
    const right = s.groups[1].id;
    s = moveEditor(s, 1, editorKey(input('a')), right, 0);
    expect(titles(s, 0)).toEqual(['b']);
    expect(titles(s, 1)).toEqual(['a', 'b']);
    expect(s.activeGroupId).toBe(right);
  });

  it('keeps both groups at least 10% wide', () => {
    const s = splitGroup(open('a'), 1);
    expect(resizeGroups(s, 0, 0.01).sizes[0]).toBeCloseTo(0.1);
    expect(resizeGroups(s, 0, 0.7).sizes).toEqual([0.7, expect.closeTo(0.3)]);
  });

  it('cycles through tabs, wrapping', () => {
    let s = open('a', 'b', 'c');
    s = cycleEditor(s, 1);
    expect(activeTab(s)?.input.title).toBe('a');
    s = cycleEditor(s, -1);
    expect(activeTab(s)?.input.title).toBe('c');
  });
});
