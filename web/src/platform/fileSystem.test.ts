import { describe, expect, it } from 'vitest';
import { basename, dirname, extname, isInside, joinPath, relativePath, resolvePath } from './fileSystem';

describe('path helpers', () => {
  it('takes Windows paths apart', () => {
    expect(basename('C:\\Games\\SOCOM.iso')).toBe('SOCOM.iso');
    expect(basename('C:\\Games\\')).toBe('Games');
    expect(dirname('C:\\Games\\SOCOM.iso')).toBe('C:\\Games');
    expect(dirname('C:\\Games')).toBe('C:\\');
    expect(dirname('C:\\')).toBe('C:\\');
    expect(joinPath('C:\\Games\\', 'a/b.txt')).toBe('C:\\Games\\a\\b.txt');
    expect(extname('C:\\x\\README.MD')).toBe('md');
    expect(extname('C:\\x\\.gitignore')).toBe('');
  });

  it('takes POSIX paths apart', () => {
    expect(basename('/home/t/file.ts')).toBe('file.ts');
    expect(dirname('/home/t/file.ts')).toBe('/home/t');
    expect(dirname('/home')).toBe('/');
    expect(joinPath('/home/t', 'src', 'a.ts')).toBe('/home/t/src/a.ts');
  });

  it('knows what is inside a folder', () => {
    expect(isInside('C:\\Proj\\src\\a.ts', 'c:\\proj')).toBe(true);
    expect(isInside('C:\\Project2\\a.ts', 'C:\\Proj')).toBe(false);
    expect(relativePath('C:\\Proj\\src\\a.ts', 'C:\\Proj\\')).toBe('src/a.ts');
    expect(relativePath('D:\\other.txt', 'C:\\Proj')).toBe('D:\\other.txt');
  });

  it('resolves relative links against a folder', () => {
    expect(resolvePath('C:\\Proj\\docs', '../img/a.png')).toBe('C:\\Proj\\img\\a.png');
    expect(resolvePath('C:\\Proj', './b.md')).toBe('C:\\Proj\\b.md');
    expect(resolvePath('C:\\Proj', '../..')).toBe('C:\\');
    expect(resolvePath('/srv/docs', '../a.md')).toBe('/srv/a.md');
  });
});
