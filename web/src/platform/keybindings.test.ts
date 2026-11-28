import { afterEach, describe, expect, it } from 'vitest';
import { findKeybinding, formatKeybinding, parseKeybinding, registerKeybinding, resetKeybindingsForTests } from './keybindings';

const key = (code: string, k: string, mods: { ctrl?: boolean; shift?: boolean; alt?: boolean } = {}) => ({
  code, key: k, ctrlKey: !!mods.ctrl, shiftKey: !!mods.shift, altKey: !!mods.alt, metaKey: false,
});

afterEach(resetKeybindingsForTests);

describe('keybindings', () => {
  it('parses and formats VS Code key strings', () => {
    expect(parseKeybinding('ctrl+shift+p')).toEqual({ ctrl: true, shift: true, alt: false, meta: false, key: 'p' });
    expect(parseKeybinding('ctrl++').key).toBe('+');
    expect(formatKeybinding('ctrl+shift+p')).toBe('Ctrl+Shift+P');
    expect(formatKeybinding('f1')).toBe('F1');
    expect(formatKeybinding('ctrl+pagedown')).toBe('Ctrl+Pagedown');
    expect(formatKeybinding('ctrl+`')).toBe('Ctrl+`');
  });

  it('matches letters by physical key, so shift does not change them', () => {
    registerKeybinding({ key: 'ctrl+shift+p', command: 'palette' });
    expect(findKeybinding(key('KeyP', 'P', { ctrl: true, shift: true }))?.command).toBe('palette');
    expect(findKeybinding(key('KeyP', 'p', { ctrl: true }))).toBeUndefined();
  });

  it('matches backquote and backslash', () => {
    registerKeybinding({ key: 'ctrl+`', command: 'terminal' });
    registerKeybinding({ key: 'ctrl+\\', command: 'split' });
    expect(findKeybinding(key('Backquote', '`', { ctrl: true }))?.command).toBe('terminal');
    expect(findKeybinding(key('Backslash', '\\', { ctrl: true }))?.command).toBe('split');
  });

  it('prefers the latest binding whose condition holds', () => {
    let editorOpen = false;
    registerKeybinding({ key: 'ctrl+w', command: 'close-window' });
    const later = registerKeybinding({ key: 'ctrl+w', command: 'close-editor', when: () => editorOpen });
    const e = key('KeyW', 'w', { ctrl: true });
    expect(findKeybinding(e)?.command).toBe('close-window');
    editorOpen = true;
    expect(findKeybinding(e)?.command).toBe('close-editor');
    later.dispose();
    expect(findKeybinding(e)?.command).toBe('close-window');
  });
});
