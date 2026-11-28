import { describe, expect, it } from 'vitest';
import { extensionOf, formatSize, matchesFilter, saveTarget } from '../platform/fileDialog';

describe('file dialog', () => {
  it('puts a typed save name in the folder, adding the filter extension to a bare name', () => {
    const filters = [{ label: 'Markdown', extensions: ['md'] }];
    expect(saveTarget('C:\\proj', 'notes', filters)).toBe('C:\\proj\\notes.md');
    expect(saveTarget('C:\\proj\\', 'notes.txt', filters)).toBe('C:\\proj\\notes.txt');
    expect(saveTarget('C:\\proj', 'D:\\other\\a.md', filters)).toBe('D:\\other\\a.md');
    expect(saveTarget('/home/u', 'a', undefined)).toBe('/home/u/a');
  });

  it('filters by extension, case-insensitively', () => {
    expect(extensionOf('Game.ISO')).toBe('iso');
    expect(extensionOf('README')).toBe('');
    expect(matchesFilter('bios.BIN', { label: 'BIOS', extensions: ['bin'] })).toBe(true);
    expect(matchesFilter('a.txt', { label: 'BIOS', extensions: ['bin'] })).toBe(false);
    expect(matchesFilter('a.txt', { label: 'All', extensions: [] })).toBe(true);
  });

  it('shows sizes in B, KB, MB and GB', () => {
    expect(formatSize(512)).toBe('512 B');
    expect(formatSize(1536)).toBe('1.5 KB');
    expect(formatSize(4 * 1024 * 1024)).toBe('4.0 MB');
    expect(formatSize(4.7 * 1024 ** 3)).toBe('4.70 GB');
  });
});
