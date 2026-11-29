import { describe, expect, it } from 'vitest';
import { cheatFormats, cheatOptions, convertCheats, detectCheatFormat, registerCheatFormat, type CheatFormat } from './cheats';

const raw: CheatFormat = { id: 'x.raw', console: 'x', name: 'Raw', raw: true, toRaw: t => t, fromRaw: t => t, detect: () => 0.1 };
const upper: CheatFormat = {
  id: 'x.upper', console: 'x', name: 'Upper', toRaw: t => t.toLowerCase(), fromRaw: t => t.toUpperCase(),
  detect: t => (t === t.toUpperCase() ? 0.8 : 0),
};
const other: CheatFormat = { id: 'y.raw', console: 'y', name: 'Raw', raw: true, toRaw: t => t, fromRaw: t => t };

describe('cheat formats', () => {
  it('convert through raw, and detect the likeliest format', () => {
    const subscriptions = [registerCheatFormat(upper), registerCheatFormat(raw), registerCheatFormat(other)];
    expect(cheatFormats('x').map(f => f.id)).toEqual(['x.raw', 'x.upper']);
    expect(convertCheats('abc 123', raw, upper)).toBe('ABC 123');
    expect(convertCheats('ABC 123', upper, raw)).toBe('abc 123');
    expect(detectCheatFormat('ABC', 'x')?.id).toBe('x.upper');
    expect(detectCheatFormat('abc', 'x')?.id).toBe('x.raw');
    expect(() => convertCheats('a', raw, other)).toThrow(/is for x/);
    subscriptions.forEach(s => s.dispose());
    expect(cheatFormats()).toEqual([]);
  });

  it('convert directly when both formats can, with their options and defaults', () => {
    const seen: unknown[] = [];
    const direct = (id: string, options: CheatFormat['options'] = []): CheatFormat => ({
      id, console: 'z', name: id, options, convert: (text, toId, values) => { seen.push(values); return `${text}>${toId}`; },
    });
    const a = direct('z.a', [{ id: 'key', label: 'Key', kind: 'number', default: 4 }]);
    const b = direct('z.b', [{ id: 'key', label: 'Key again', kind: 'number', default: 9 }, { id: 'on', label: 'On', kind: 'boolean', default: false }]);
    expect(cheatOptions(a, b).map(o => o.label)).toEqual(['Key', 'On']);
    expect(convertCheats('codes', a, b, { on: true })).toBe('codes>z.b');
    expect(seen).toEqual([{ key: 4, on: true }]);
  });
});
