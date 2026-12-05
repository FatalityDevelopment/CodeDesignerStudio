import { describe, expect, it } from 'vitest';
import type { ConfigurationNode } from '../../platform/configuration';
import { sectionTree } from './settingsEditor';

const node = (id: string, order: number, parent?: string): ConfigurationNode => ({ id, title: id, order, properties: {}, ...(parent ? { parent } : {}) });

describe('the Settings table of contents', () => {
  it("puts each console's sections under it, in order, and orphans at the top", () => {
    const tree = sectionTree([node('editor', 10), node('packs', 13), node('pack.nds', 31, 'packs'), node('pack.ps2', 32, 'packs'),
      node('ps2Emulator', 15, 'pack.ps2'), node('ps2Online', 16, 'pack.ps2'), node('lost', 40, 'pack.gone')]);
    expect(tree.map(t => `${'  '.repeat(t.depth)}${t.node.id}`)).toEqual([
      'editor', 'packs', '  pack.nds', '  pack.ps2', '    ps2Emulator', '    ps2Online', 'lost',
    ]);
  });
  it('survives a section that names itself as its parent', () => {
    expect(sectionTree([node('a', 1, 'b'), node('b', 2, 'a')]).length).toBe(0);
  });
});
