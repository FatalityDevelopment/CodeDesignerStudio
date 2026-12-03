// The PS2's save media for the AI's media tools (web/src/platform/mediaBrowsers.ts): memory cards (.ps2 images and
// PCSX2-style folder cards) and hard disk images (APA partitions, PFS files), read with the same code the memory
// card editor and the hard disk browser use. Cards can also take saves (any format the card editor imports) and
// lose them; disks are read only.

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import type { MediaBrowser, MediaEntry, MediaListing } from '../../../web/src/platform/mediaBrowsers';
import { FolderCard, ImageCard, type CardFiles, type CardSource } from './cardSource';
import { cachedReader, HddImage, parsePs2xIconSys, type Pfs } from './hdd';
import { HDD_EDITOR } from './hddEditor';
import { iconSysTitle, MAGIC, MemoryCard } from './memcard';
import { MEMORY_CARD_EDITOR } from './memoryCardEditor';
import { readSave } from './saveFormats';

/** The folder of a hard disk partition's attribute-area files (system.cnf, icon.sys, list.ico...). */
export const HEADER_FOLDER = '#header';

const ascii = (b: Uint8Array) => String.fromCharCode(...b);
const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** A save's title, from its icon.sys. */
function titleOf(card: CardSource, save: string): string | undefined {
  try { return iconSysTitle(card.readFile(save, 'icon.sys')); } catch { return undefined; }
}

/** What a card lists: its saves (with titles), or one save's files. */
export function cardListing(card: CardSource, name: string, inner: string[]): MediaListing {
  const saves = card.saves();
  if (!inner.length) {
    const { total, free } = card.space();
    return {
      title: name,
      entries: saves.map(s => ({ name: s.name, kind: 'save', size: s.sizeOnCard, modified: s.modified, detail: titleOf(card, s.name) })),
      notes: [`${card.kind === 'folder' ? 'folder card' : 'card image'}`, `${Math.round(free / 1024)} KB free of ${Math.round(total / 1024)} KB`, ...card.notes()],
    };
  }
  const save = saves.find(s => s.name.toLowerCase() === inner[0].toLowerCase());
  if (!save) { throw new Error(`There is no save ${inner[0]} on ${name}.`); }
  if (inner.length > 1) { throw new Error(`${inner.slice(1).join('/')} is a file, not a folder: read it instead.`); }
  return {
    title: `${name}/${save.name}`,
    entries: save.files.map(f => ({ name: f.name, kind: 'file', size: f.size, modified: f.modified })),
    notes: [titleOf(card, save.name) ?? 'no icon.sys'],
  };
}

/** A save as a .psu, or one of its files. */
export function cardRead(card: CardSource, inner: string[]): { bytes: Uint8Array; name: string } {
  const save = card.saves().find(s => s.name.toLowerCase() === (inner[0] ?? '').toLowerCase());
  if (!save) { throw new Error(inner.length ? `There is no save ${inner[0]}.` : 'Which save? Give its name (and a file in it, or none for the whole save as a .psu).'); }
  if (inner.length === 1) { return { bytes: card.exportPsu(save.name), name: `${save.name}.psu` }; }
  const file = save.files.find(f => f.name.toLowerCase() === inner[1].toLowerCase());
  if (!file) { throw new Error(`${save.name} has no file ${inner[1]}.`); }
  return { bytes: card.readFile(save.name, file.name), name: file.name };
}

export function mediaBrowsers(api: PackApi): MediaBrowser[] {
  const files: CardFiles = { read: api.files.read, write: api.files.write, list: api.files.list, mkdir: api.files.mkdir, delete: api.files.delete };

  const openCard = async (path: string): Promise<CardSource> =>
    (await api.files.stat(path)).type === 'directory'
      ? FolderCard.open(path, files)
      : new ImageCard(new MemoryCard(await api.files.read(path)), path, files);

  const memoryCard: MediaBrowser = {
    id: 'ps2.memoryCard',
    name: 'PS2 memory card (.ps2 image or folder card)',
    async accepts(path, type) {
      if (type === 'file') {
        return ascii((await api.files.readRange(path, 0, MAGIC.length)).subarray(0, MAGIC.length)) === MAGIC;
      }
      // A folder card: PCSX2's superblock or index, or game save folders (BASCUS-97275SOCOMII...).
      const children = await api.files.list(path);
      return children.some(c => c.name.startsWith('_pcsx2_') || (c.type === 'directory' && /^B[AEI][A-Z]{2}[-P]?\d/.test(c.name)));
    },
    async list(path, inner) { return cardListing(await openCard(path), baseName(path), inner); },
    async read(path, inner) { return cardRead(await openCard(path), inner); },
    async importSave(path, bytes, options) { return (await openCard(path)).importSave(await readSave(bytes), options); },
    async deleteSave(path, save) { await (await openCard(path)).deleteSave(save); },
    open(path) { api.editors.open({ typeId: MEMORY_CARD_EDITOR, resource: path, title: baseName(path), icon: 'save', description: path }); },
  };

  const openDisk = async (path: string) => {
    const { size } = await api.files.stat(path);
    return HddImage.open(cachedReader(size, (o, l) => api.files.readRange(path, o, l)));
  };
  const pfsOf = async (hdd: HddImage, id: string): Promise<{ pfs: Pfs | null; partition: ReturnType<HddImage['partition']> }> => {
    const partition = hdd.partition(id);
    return { partition, pfs: await hdd.pfs(partition) };
  };

  const hardDisk: MediaBrowser = {
    id: 'ps2.hdd',
    name: 'PS2 hard disk image (APA partitions, PFS files)',
    async accepts(path, type) {
      if (type !== 'file') { return false; }
      try { await openDisk(path); return true; } catch { return false; }
    },
    async list(path, inner) {
      const hdd = await openDisk(path);
      if (!inner.length) {
        const entries: MediaEntry[] = [];
        for (const p of hdd.partitions) {
          const header = await hdd.headerFiles(p).catch(() => []);
          const sysFile = header.find(f => f.name === 'icon.sys');
          const sys = sysFile ? parsePs2xIconSys(await hdd.readHeaderFile(p, sysFile), { normal: 'list.ico', delete: 'del.ico' }) : undefined;
          const pfs = await hdd.pfs(p).catch(() => null);
          entries.push({ name: p.id, kind: 'partition', size: p.length * 512, modified: p.created, detail: [sys?.title, pfs ? 'PFS' : 'no file system', `type 0x${p.type.toString(16)}`].filter(Boolean).join(', ') });
        }
        return { title: baseName(path), entries, notes: [`${hdd.partitions.length} partitions`] };
      }
      const [id, ...rest] = inner;
      const { pfs, partition } = await pfsOf(hdd, id);
      if (rest[0] === HEADER_FOLDER) {
        const header = await hdd.headerFiles(partition);
        return { title: `${partition.id}/${HEADER_FOLDER}`, entries: header.map(f => ({ name: f.name, kind: 'file', size: f.size })) };
      }
      const entries: MediaEntry[] = [];
      if (!rest.length && (await hdd.headerFiles(partition)).length) {
        entries.push({ name: HEADER_FOLDER, kind: 'folder', detail: 'the partition\'s attribute-area files (system.cnf, icon.sys, list.ico...)' });
      }
      if (pfs) {
        for (const e of await pfs.list(rest)) {
          entries.push({ name: e.name, kind: e.directory ? 'folder' : 'file', size: e.directory ? undefined : e.size, modified: e.modified });
        }
      }
      return { title: [partition.id, ...rest].join('/'), entries, notes: pfs ? undefined : ['no PFS file system'] };
    },
    async read(path, inner) {
      const hdd = await openDisk(path);
      const [id, ...rest] = inner;
      if (!id || !rest.length) { throw new Error('Which file? Give the partition and the file\'s path in it.'); }
      const { pfs, partition } = await pfsOf(hdd, id);
      if (rest[0] === HEADER_FOLDER) {
        const file = (await hdd.headerFiles(partition)).find(f => f.name.toLowerCase() === (rest[1] ?? '').toLowerCase());
        if (!file) { throw new Error(`${partition.id} has no header file ${rest[1] ?? ''}.`); }
        return { bytes: await hdd.readHeaderFile(partition, file), name: file.name };
      }
      if (!pfs) { throw new Error(`${partition.id} has no PFS file system.`); }
      return { bytes: await pfs.read(rest), name: rest[rest.length - 1] };
    },
    open(path) { api.editors.open({ typeId: HDD_EDITOR, resource: path, title: baseName(path), icon: 'server', description: path }); },
  };

  return [memoryCard, hardDisk];
}
