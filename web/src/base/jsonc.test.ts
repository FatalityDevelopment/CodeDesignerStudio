import { describe, expect, it } from 'vitest';
import { parseJsonc, setJsoncProperty } from './jsonc';

const settings = `{
    // Editor
    "editor.fontSize": 14, // big enough
    "files.exclude": ["node_modules", "dist"],
    /* terminal */
    "terminal.integrated.fontSize": 13,
}
`;

describe('parseJsonc', () => {
  it('reads comments and trailing commas', () => {
    expect(parseJsonc(settings)).toEqual({
      'editor.fontSize': 14, 'files.exclude': ['node_modules', 'dist'], 'terminal.integrated.fontSize': 13,
    });
  });

  it('keeps comment-like text inside strings', () => {
    expect(parseJsonc('{ "url": "http://x/*y*/", "s": "a,}" }')).toEqual({ url: 'http://x/*y*/', s: 'a,}' });
  });

  it('treats blank text as an empty object and throws on malformed text', () => {
    expect(parseJsonc('  // nothing\n')).toEqual({});
    expect(() => parseJsonc('{ "a": }')).toThrow();
  });
});

describe('setJsoncProperty', () => {
  it('replaces a value and keeps the comments around it', () => {
    const out = setJsoncProperty(settings, 'editor.fontSize', 16);
    expect(out).toContain('"editor.fontSize": 16, // big enough');
    expect(out).toContain('// Editor');
    expect(parseJsonc(out)).toMatchObject({ 'editor.fontSize': 16 });
  });

  it('replaces nested values whole', () => {
    const out = setJsoncProperty(settings, 'files.exclude', ['.git']);
    expect(parseJsonc(out)).toMatchObject({ 'files.exclude': ['.git'] });
  });

  it('adds after a trailing comma without doubling it', () => {
    const out = setJsoncProperty(settings, 'editor.wordWrap', 'on');
    expect(out).toContain('"terminal.integrated.fontSize": 13,\n    "editor.wordWrap": "on"');
    expect(parseJsonc(out)).toMatchObject({ 'editor.wordWrap': 'on', 'terminal.integrated.fontSize': 13 });
  });

  it('adds to objects without a trailing comma, and to empty ones', () => {
    expect(parseJsonc(setJsoncProperty('{\n    "a": 1\n}', 'b', true))).toEqual({ a: 1, b: true });
    expect(setJsoncProperty('{\n}\n', 'a', 1)).toBe('{\n    "a": 1\n}\n');
    expect(parseJsonc(setJsoncProperty('', 'a', 1))).toEqual({ a: 1 });
  });

  it('removes the first, a middle and the only property', () => {
    const first = setJsoncProperty('{ "a": 1, "b": 2 }', 'a', undefined);
    expect(parseJsonc(first)).toEqual({ b: 2 });
    const middle = setJsoncProperty(settings, 'files.exclude', undefined);
    expect(parseJsonc(middle)).toEqual({ 'editor.fontSize': 14, 'terminal.integrated.fontSize': 13 });
    expect(parseJsonc(setJsoncProperty('{ "a": 1 }', 'a', undefined))).toEqual({});
    expect(setJsoncProperty(settings, 'missing', undefined)).toBe(settings);
  });
});
