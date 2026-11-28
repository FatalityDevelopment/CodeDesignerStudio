import { describe, expect, it } from 'vitest';
import { isValidSetting, type SettingSchema } from '../platform/configuration';
import { fuzzyScore } from '../platform/quickInput';
import { closedTabs, editorKey, initialEditorState, openEditor, replaceInput, setDirtyByKey, splitGroup } from '../workbench/editors';
import { hexRow } from './files/hexView';
import { renderMarkdown, slugify } from './markdown/markdownPreview';
import { settingTitle } from './settings/settingsEditor';

describe('settings', () => {
  const schema = (s: Partial<SettingSchema>): SettingSchema => ({ type: 'string', default: '', description: '', ...s });

  it('validates values against their schema', () => {
    expect(isValidSetting(schema({ type: 'number', minimum: 6, maximum: 100 }), 14)).toBe(true);
    expect(isValidSetting(schema({ type: 'number', minimum: 6 }), 2)).toBe(false);
    expect(isValidSetting(schema({ type: 'number' }), '14')).toBe(false);
    expect(isValidSetting(schema({ type: 'integer' }), 1.5)).toBe(false);
    expect(isValidSetting(schema({ enum: ['off', 'on'] }), 'on')).toBe(true);
    expect(isValidSetting(schema({ enum: ['off', 'on'] }), 'sometimes')).toBe(false);
    expect(isValidSetting(schema({ type: 'array', items: { type: 'number' } }), [80, 120])).toBe(true);
    expect(isValidSetting(schema({ type: 'array', items: { type: 'number' } }), ['80'])).toBe(false);
    expect(isValidSetting(schema({ type: 'boolean' }), 'true')).toBe(false);
  });

  it('titles settings as VS Code does', () => {
    expect(settingTitle('editor.fontSize')).toEqual({ category: 'Editor', name: 'Font Size' });
    expect(settingTitle('editor.minimap.enabled')).toEqual({ category: 'Editor › Minimap', name: 'Enabled' });
    expect(settingTitle('terminal.integrated.defaultProfile.windows')).toEqual({ category: 'Terminal › Integrated › Default Profile', name: 'Windows' });
  });
});

describe('markdown', () => {
  it('gives headings GitHub-style anchors, numbering duplicates', () => {
    const html = renderMarkdown('# Hello, World!\n\n## Hello, World!\n\n### Ünïcode `code`', false);
    expect(html).toContain('<h1 id="hello-world">');
    expect(html).toContain('<h2 id="hello-world-1">');
    expect(html).toContain('<h3 id="ünïcode-code">');
    expect(slugify('A  B')).toBe('a--b');
  });

  it('marks fenced code with its language and escapes it', () => {
    const html = renderMarkdown('```ts\nconst a = 1 < 2;\n```', false);
    expect(html).toContain('<code data-lang="ts">const a = 1 &lt; 2;</code>');
  });

  it('renders line breaks only when asked', () => {
    expect(renderMarkdown('a\nb', true)).toContain('<br>');
    expect(renderMarkdown('a\nb', false)).not.toContain('<br>');
  });
});

describe('hex view', () => {
  it('formats a row of bytes with ASCII', () => {
    const bytes = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x41]);
    expect(hexRow(bytes, 0)).toEqual({ hex: '7f 45 4c 46 01 01 01 00  00 00 00 00 00 00 00 00', ascii: '.ELF............' });
    expect(hexRow(bytes, 16)).toEqual({ hex: '41', ascii: 'A' });
  });
});

describe('quick open matching', () => {
  it('matches characters in order and prefers file names', () => {
    expect(fuzzyScore('src/workbench/editors.ts', 'edts')).not.toBeNull();
    expect(fuzzyScore('src/workbench/editors.ts', 'zzz')).toBeNull();
    const inName = fuzzyScore('docs/editors.md', 'edit')!;
    const inFolder = fuzzyScore('editing/readme.md', 'edit')!;
    expect(inName).toBeGreaterThan(inFolder);
  });
});

describe('editor model: dirty and renamed editors', () => {
  const input = (resource: string) => ({ typeId: 'file', resource, title: resource });

  it('only counts a close as losing a file when no group still shows it', () => {
    const before = splitGroup(openEditor(initialEditorState(), input('a')), 1);
    const leftOnly = { ...before, groups: [before.groups[0], { ...before.groups[1], tabs: [] }] };
    expect(closedTabs(before, leftOnly)).toEqual([]);
    expect(closedTabs(before, initialEditorState()).map(t => t.input.resource)).toEqual(['a']);
  });

  it('marks every tab of a file dirty, keeping a dirty preview', () => {
    let s = openEditor(initialEditorState(), input('a'), { preview: true });
    s = setDirtyByKey(s, editorKey(input('a')), true);
    expect(s.groups[0].tabs[0]).toMatchObject({ dirty: true, preview: false });
  });

  it('replaces an input everywhere it is shown (save as)', () => {
    let s = splitGroup(openEditor(initialEditorState(), input('untitled:Untitled-1')), 1);
    s = replaceInput(s, editorKey(input('untitled:Untitled-1')), input('C:\\a.txt'));
    expect(s.groups.map(g => g.tabs.map(t => t.input.resource))).toEqual([['C:\\a.txt'], ['C:\\a.txt']]);
    expect(s.groups[0].activeKey).toBe(editorKey(input('C:\\a.txt')));
  });
});
