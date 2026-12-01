import { describe, expect, it } from 'vitest';
import { allocatableClusters, FolderCard, formatIndex, ImageCard, parseIndex, type CardFiles } from './cardSource';
import { MemoryCard, packEntry, Mode } from './memcard';

/** Files and folders in memory, with "/" paths. */
function memoryFiles(initial: Record<string, string | Uint8Array> = {}) {
  const files = new Map<string, Uint8Array>();
  const dirs = new Set<string>(['/card']);
  for (const [path, data] of Object.entries(initial)) {
    files.set(path, typeof data === 'string' ? new TextEncoder().encode(data) : data);
    for (let d = path.slice(0, path.lastIndexOf('/')); d; d = d.slice(0, d.lastIndexOf('/'))) { dirs.add(d); }
  }
  const api: CardFiles = {
    read: async p => { const f = files.get(p); if (!f) { throw new Error(`no ${p}`); } return f; },
    write: async (p, b) => { files.set(p, b); },
    list: async dir => {
      const children = new Map<string, 'file' | 'directory'>();
      for (const p of files.keys()) { if (p.startsWith(`${dir}/`) && !p.slice(dir.length + 1).includes('/')) { children.set(p, 'file'); } }
      for (const p of dirs) { if (p.startsWith(`${dir}/`) && !p.slice(dir.length + 1).includes('/')) { children.set(p, 'directory'); } }
      return [...children].map(([path, type]) => ({ name: path.slice(dir.length + 1), path, type, size: files.get(path)?.length ?? 0, mtime: 1_700_000_000_000 }));
    },
    mkdir: async p => { dirs.add(p); },
    delete: async p => {
      for (const k of [...files.keys()]) { if (k === p || k.startsWith(`${p}/`)) { files.delete(k); } }
      for (const k of [...dirs]) { if (k === p || k.startsWith(`${p}/`)) { dirs.delete(k); } }
    },
  };
  return { api, files, dirs };
}

describe('folder memory cards', () => {
  it('reads _pcsx2_index in block and flow style, old %ROOT included', () => {
    const block = parseIndex('$ROOT:\n  timeCreated: 100\n  timeModified: 200\n"icon.sys":\n  order: 2\n  timeModified: 5\nBESLES-12345:\n  order: 1\n');
    expect(block.get('$ROOT')).toEqual({ created: 100, modified: 200 });
    expect(block.get('icon.sys')).toEqual({ order: 2, modified: 5 });
    expect(block.get('BESLES-12345')).toEqual({ order: 1 });
    const flow = parseIndex('{%ROOT: {timeCreated: 1, timeModified: 2}, data.bin: {order: 3, timeCreated: 4, timeModified: 5}}');
    expect(flow.get('$ROOT')).toEqual({ created: 1, modified: 2 });
    expect(flow.get('data.bin')).toEqual({ order: 3, created: 4, modified: 5 });
  });

  it('writes an index it reads back', () => {
    const d = new Date(1_600_000_000_000);
    const ix = parseIndex(formatIndex({ created: d, modified: d }, [{ name: 'a b:c', created: d, modified: d }, { name: 'icon.sys', created: d, modified: d }]));
    expect(ix.get('$ROOT')).toEqual({ created: 1_600_000_000 + 9 * 3600, modified: 1_600_000_000 + 9 * 3600 });
    expect(ix.get('a b:c')?.order).toBe(1);
    expect(ix.get('icon.sys')?.order).toBe(2);
  });

  it('lists saves and their files in index order, skipping PCSX2\'s own files', async () => {
    const { api } = memoryFiles({
      '/card/_pcsx2_superblock': new Uint8Array(512),
      '/card/BASLUS-1/_pcsx2_index': '$ROOT:\n  timeCreated: 1000\n  timeModified: 2000\nicon.sys:\n  order: 2\nsave.dat:\n  order: 1\n',
      '/card/BASLUS-1/icon.sys': new Uint8Array(964),
      '/card/BASLUS-1/save.dat': new Uint8Array(3000),
      '/card/BASLUS-1/_pcsx2_meta/save.dat': new Uint8Array(512),
    });
    const card = await FolderCard.open('/card', api);
    const [save] = card.saves();
    expect(save.name).toBe('BASLUS-1');
    expect(save.files.map(f => f.name)).toEqual(['save.dat', 'icon.sys']);
    // The index holds the card's Japan-time fields read as UTC.
    expect(save.created.getTime()).toBe(1_000_000 - 9 * 3600_000);
    expect(save.modified.getTime()).toBe(2_000_000 - 9 * 3600_000);
    expect(save.sizeOnCard).toBe((2 + 1 + 3) * 1024);
    expect(card.readFile('baslus-1', 'SAVE.DAT').length).toBe(3000);
    expect(card.space().total).toBe(allocatableClusters() * 1024);
    expect(card.space().free).toBe(card.space().total - save.sizeOnCard - 2 * 1024);
  });

  it('takes the save\'s times from _pcsx2_meta_directory when there is one', async () => {
    const created = new Date(Date.UTC(2004, 4, 5, 6, 7, 8));
    const meta = packEntry({ mode: Mode.Dir | Mode.Exists, length: 3, created, cluster: 0, parentEntry: 0, modified: created, attr: 0, name: 'X' });
    const { api } = memoryFiles({ '/card/X/_pcsx2_meta_directory': meta, '/card/X/f': new Uint8Array(1) });
    const card = await FolderCard.open('/card', api);
    expect(card.saves()[0].created.getTime()).toBe(created.getTime());
  });

  it('moves saves between a card image and a folder card as .psu', async () => {
    const { api: imgFiles } = memoryFiles();
    const image = new ImageCard(new MemoryCard(MemoryCard.format()), '/img.ps2', imgFiles);
    const { api, files, dirs } = memoryFiles({
      '/card/BESCES-5/icon.sys': new Uint8Array([1, 2, 3]),
      '/card/BESCES-5/data': new Uint8Array(2500).fill(7),
    });
    const folder = await FolderCard.open('/card', api);
    expect(await image.importPsu(folder.exportPsu('BESCES-5'))).toBe('BESCES-5');
    expect(Array.from(image.readFile('BESCES-5', 'icon.sys'))).toEqual([1, 2, 3]);
    expect(image.readFile('BESCES-5', 'data').length).toBe(2500);

    await folder.deleteSave('BESCES-5');
    expect(dirs.has('/card/BESCES-5')).toBe(false);
    expect(folder.saves()).toEqual([]);
    expect(await folder.importPsu(image.exportPsu('BESCES-5'))).toBe('BESCES-5');
    expect(files.get('/card/BESCES-5/data')?.length).toBe(2500);
    expect(parseIndex(new TextDecoder().decode(files.get('/card/BESCES-5/_pcsx2_index'))).get('icon.sys')?.order).toBe(2);
    await expect(folder.importPsu(image.exportPsu('BESCES-5'))).rejects.toThrow(/already on this card/);
    expect(await folder.importPsu(image.exportPsu('BESCES-5'), { overwrite: true })).toBe('BESCES-5');
    expect(folder.saves().length).toBe(1);
  });
});
