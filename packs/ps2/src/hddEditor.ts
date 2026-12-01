// The PS2 hard disk editor: an HDD image's partitions (installed games with their 3D icons and titles from the
// partition's attribute area), and each partition's files to browse and export. Saves kept on the disk (folders
// with an icon.sys, as in __common) show their icon too. Read only: the image is read in ranges, never whole.

import type { ReactNode } from 'react';
import type { EditorInput } from '../../../web/src/workbench/editors';
import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { cachedReader, HddImage, parsePs2xIconSys, type HeaderFile, type Partition, type Pfs, type PfsEntry } from './hdd';
import { parseIcon, parseIconSys, type IconModel, type IconSys } from './icon';
import { iconCanvas } from './iconCanvas';
import { iconSysTitle } from './memcard';

export const HDD_EDITOR = 'ps2.hdd';

function size(n: number): string {
  if (n >= 1024 ** 3) { return `${(n / 1024 ** 3).toFixed(2).replace(/\.?0+$/, '')} GB`; }
  if (n >= 1024 * 1024) { return `${(n / 1024 / 1024).toFixed(1).replace(/\.0$/, '')} MB`; }
  return `${Math.ceil(n / 1024)} KB`;
}

const sep = (path: string) => (path.includes('\\') ? '\\' : '/');

/** What a partition shows: its installed game's icon and title, and its file system. */
interface PartitionInfo {
  header: HeaderFile[];
  sys?: IconSys;
  model?: IconModel;
  delModel?: IconModel;
  pfs: Pfs | null;
}

async function partitionInfo(hdd: HddImage, p: Partition): Promise<PartitionInfo> {
  const header = await hdd.headerFiles(p);
  const file = (name: string) => header.find(f => f.name === name);
  const model = async (name: string) => {
    const f = file(name);
    if (!f) { return undefined; }
    try { return parseIcon(await hdd.readHeaderFile(p, f)); } catch { return undefined; }
  };
  const sysFile = file('icon.sys');
  const sys = sysFile ? parsePs2xIconSys(await hdd.readHeaderFile(p, sysFile), { normal: 'list.ico', delete: 'del.ico' }) : undefined;
  return { header, sys, model: await model('list.ico'), delModel: await model('del.ico'), pfs: await hdd.pfs(p) };
}

/** A folder's save icon: its icon.sys (the memory card form) and the model it names. */
async function folderIcon(pfs: Pfs, path: string[], entries: PfsEntry[]): Promise<{ sys: IconSys; model?: IconModel } | undefined> {
  if (!entries.some(e => !e.directory && e.name.toLowerCase() === 'icon.sys')) { return undefined; }
  try {
    const sys = parseIconSys(await pfs.read([...path, 'icon.sys']), iconSysTitle);
    let model: IconModel | undefined;
    try { model = parseIcon(await pfs.read([...path, sys.iconFiles.normal])); } catch { /* the console's own icon */ }
    return { sys, model };
  } catch { return undefined; }
}

export function hddEditor(api: PackApi): (input: EditorInput) => ReactNode {
  const { React, h } = api;
  const Icon = iconCanvas(api);

  function PartitionRow({ part, info, selected, onSelect }: { part: Partition; info?: PartitionInfo; selected: boolean; onSelect: () => void }) {
    const view = React.useMemo(() => ({ model: info?.model, sys: info?.sys }), [info]);
    const title = info?.sys?.title;
    return h('div', { className: `ps2mc-save${selected ? ' selected' : ''}`, onClick: onSelect, role: 'option', 'aria-selected': selected },
      h(Icon, { view, className: 'ps2mc-thumb', fallback: part.id.startsWith('__') ? 'server' : 'database' }),
      h('div', { className: 'ps2mc-save-text' },
        h('div', { className: 'ps2mc-title' }, title || part.id),
        h('div', { className: 'muted ps2mc-folder' }, title ? part.id : '')),
      h('div', { className: 'ps2mc-save-meta muted' }, h('div', null, size(part.length * 512))));
  }

  function Files({ part, pfs, path, onOpen }: { part: Partition; pfs: Pfs | null; path: string[]; onOpen: (path: string[]) => void }) {
    const [entries, setEntries] = React.useState<PfsEntry[] | null>(null);
    const [icon, setIcon] = React.useState<{ sys: IconSys; model?: IconModel } | undefined>();
    const [error, setError] = React.useState<string | null>(null);
    React.useEffect(() => {
      let live = true;
      setEntries(null); setIcon(undefined); setError(null);
      if (!pfs) { return; }
      void pfs.list(path).then(async list => {
        if (!live) { return; }
        setEntries(list);
        const found = await folderIcon(pfs, path, list);
        if (live) { setIcon(found); }
      }).catch(err => live && setError((err as Error).message));
      return () => { live = false; };
    }, [pfs, path.join('/')]);
    const view = React.useMemo(() => ({ model: icon?.model, sys: icon?.sys, background: true }), [icon]);

    const exportEntry = (e: PfsEntry) => void (async () => {
      const at = [...path, e.name];
      if (e.directory) {
        const dir = await api.input.file({ title: `Export ${e.name} into…`, key: 'ps2.hddExport', folders: true });
        if (!dir) { return; }
        const copy = async (from: string[], to: string) => {
          await api.files.mkdir(to);
          for (const c of await pfs!.list(from)) {
            const target = `${to}${sep(to)}${c.name}`;
            if (c.directory) { await copy([...from, c.name], target); } else { await api.files.write(target, await pfs!.read([...from, c.name])); }
          }
        };
        const target = `${dir}${sep(dir)}${e.name}`;
        await copy(at, target);
        api.notifications.info(`Exported ${e.name} to ${target}.`);
        return;
      }
      const target = await api.input.file({ title: `Export ${e.name}`, save: true, key: 'ps2.hddExport', defaultPath: e.name });
      if (!target) { return; }
      await api.files.write(target, await pfs!.read(at));
      api.notifications.info(`Exported ${e.name} to ${target}.`);
    })().catch(err => api.notifications.error((err as Error).message));

    if (!pfs) { return h('p', { className: 'muted' }, 'This partition has no PFS file system.'); }
    return h('div', { className: 'ps2hdd-files' },
      h('div', { className: 'ps2hdd-crumbs' },
        [part.id, ...path].map((name, i) => h(React.Fragment, { key: i },
          i ? h('span', { className: 'codicon codicon-chevron-right muted' }) : null,
          h('button', { className: 'link-button', onClick: () => onOpen(path.slice(0, i)) }, name)))),
      icon ? h('div', { className: 'ps2hdd-folder-icon' },
        h('div', { className: 'ps2mc-stage ps2hdd-small-stage' }, h(Icon, { view, className: 'ps2mc-stage-canvas' })),
        h('div', null, h('div', { className: 'ps2mc-preview-title' }, icon.sys.title || path.at(-1)), h('div', { className: 'muted ps2mc-folder' }, path.join('/')))) : null,
      error ? h('p', { className: 'muted' }, error) : null,
      entries === null && !error ? h('p', { className: 'muted' }, 'Reading…') : null,
      entries?.length === 0 ? h('p', { className: 'muted' }, 'Empty.') : null,
      entries?.length ? h('table', { className: 'ps2mc-files' },
        h('thead', null, h('tr', null, h('th', null, 'Name'), h('th', { className: 'ps2mc-num' }, 'Size'), h('th', null, 'Modified'), h('th', null))),
        h('tbody', null, entries.map(e => h('tr', { key: e.name, className: e.directory ? 'ps2hdd-dir' : '', onDoubleClick: () => e.directory && onOpen([...path, e.name]) },
          h('td', null, h('span', { className: `codicon codicon-${e.directory ? 'folder' : 'file'}` }), ' ',
            e.directory ? h('button', { className: 'link-button', onClick: () => onOpen([...path, e.name]) }, e.name) : h('code', null, e.name)),
          h('td', { className: 'ps2mc-num' }, e.directory ? '' : e.size.toLocaleString()),
          h('td', null, e.modified.getTime() ? e.modified.toLocaleString() : ''),
          h('td', { className: 'ps2mc-num' }, h('button', { className: 'link-button', onClick: () => exportEntry(e) }, 'Export…')))))) : null);
  }

  function Preview({ hdd, part, info }: { hdd: HddImage; part: Partition; info?: PartitionInfo }) {
    const [path, setPath] = React.useState<string[]>([]);
    const [which, setWhich] = React.useState<'list' | 'del'>('list');
    React.useEffect(() => { setPath([]); setWhich('list'); }, [part.id]);
    const model = which === 'del' ? info?.delModel ?? info?.model : info?.model;
    const view = React.useMemo(() => ({ model, sys: info?.sys, background: true }), [model, info]);
    const exportHeader = (f: HeaderFile) => void (async () => {
      const target = await api.input.file({ title: `Export ${f.name}`, save: true, key: 'ps2.hddExport', defaultPath: f.name });
      if (!target) { return; }
      await api.files.write(target, await hdd.readHeaderFile(part, f));
      api.notifications.info(`Exported ${f.name} to ${target}.`);
    })().catch(err => api.notifications.error((err as Error).message));
    return h('div', { className: 'ps2mc-preview' },
      info?.model ? h('div', { className: 'ps2mc-stage ps2hdd-stage' }, h(Icon, { view, className: 'ps2mc-stage-canvas' })) : null,
      info?.model && info.delModel ? h('div', { className: 'ps2mc-variants', role: 'tablist' }, (['list', 'del'] as const).map(k =>
        h('button', { key: k, role: 'tab', 'aria-selected': which === k, className: `ps2mc-variant${which === k ? ' active' : ''}`, onClick: () => setWhich(k) },
          k === 'list' ? 'List' : 'Delete'))) : null,
      h('div', { className: 'ps2mc-preview-title' }, info?.sys?.title || part.id),
      h('dl', { className: 'ps2mc-details' },
        h('dt', null, 'Partition'), h('dd', null, h('code', null, part.id)),
        h('dt', null, 'Size'), h('dd', null, `${size(part.length * 512)}${part.subs.length ? ` (${part.subs.length + 1} parts)` : ''}`),
        h('dt', null, 'Start'), h('dd', null, `sector 0x${part.start.toString(16)}`),
        h('dt', null, 'Created'), h('dd', null, part.created.getTime() ? part.created.toLocaleString() : '—')),
      info?.header.length ? h('div', { className: 'ps2hdd-header-files' },
        h('div', { className: 'ps2hdd-section' }, 'Partition header'),
        h('table', { className: 'ps2mc-files' }, h('tbody', null, info.header.map(f => h('tr', { key: f.name },
          h('td', null, h('code', null, f.name)), h('td', { className: 'ps2mc-num' }, f.size.toLocaleString()),
          h('td', { className: 'ps2mc-num' }, h('button', { className: 'link-button', onClick: () => exportHeader(f) }, 'Export…'))))))) : null,
      h('div', { className: 'ps2hdd-section' }, 'Files'),
      info ? h(Files, { part, pfs: info.pfs, path, onOpen: setPath }) : h('p', { className: 'muted' }, 'Reading…'));
  }

  function DiskView({ path }: { path: string }) {
    const [hdd, setHdd] = React.useState<HddImage | null>(null);
    const [diskSize, setDiskSize] = React.useState(0);
    const [problem, setProblem] = React.useState<string | null>(null);
    const [infos, setInfos] = React.useState(new Map<string, PartitionInfo>());
    const [selected, setSelected] = React.useState<string | null>(null);

    const load = async () => {
      try {
        const { size: total } = await api.files.stat(path);
        const disk = cachedReader(total, (o, l) => api.files.readRange(path, o, l));
        const image = await HddImage.open(disk);
        setDiskSize(total);
        setHdd(image);
        setProblem(null);
        setInfos(new Map());
        for (const p of image.partitions) {
          const info = await partitionInfo(image, p).catch(() => ({ header: [], pfs: null }) as PartitionInfo);
          setInfos(m => new Map(m).set(p.id, info));
        }
      } catch (err) {
        setHdd(null);
        setProblem((err as Error).message);
      }
    };
    React.useEffect(() => { void load(); }, [path]);

    const parts = hdd?.partitions ?? [];
    const current = parts.find(p => p.id === selected) ?? parts[0];
    const used = parts.reduce((n, p) => n + p.length * 512, 0);
    const onKeyDown = (e: { key: string; preventDefault(): void }) => {
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') { return; }
      const i = parts.findIndex(p => p.id === current?.id);
      const next = parts[Math.max(0, Math.min(parts.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
      if (next) { setSelected(next.id); e.preventDefault(); }
    };
    return h('div', { className: 'ps2mc' },
      h('div', { className: 'ps2mc-header' },
        h('h1', null, path.split(/[\\/]/).pop()),
        h('span', { className: 'muted' }, hdd
          ? ['PS2 hard disk', `${parts.length} partition${parts.length === 1 ? '' : 's'}`, `${size(used)} of ${size(diskSize)} partitioned`, 'read only'].join(' · ')
          : 'PS2 hard disk'),
        h('span', { className: 'spacer' }),
        h('button', { className: 'button secondary', onClick: () => void load() }, 'Reload')),
      hdd && diskSize ? h('div', { className: 'ps2mc-space', title: `${size(used)} of ${size(diskSize)}` },
        h('div', { style: { width: `${Math.min(100, (used / diskSize) * 100)}%` } })) : null,
      problem ? h('div', { className: 'account-card' }, h('p', null, problem)) : null,
      hdd ? (parts.length
        ? h('div', { className: 'ps2mc-body ps2hdd-body' },
          h('div', { className: 'ps2mc-list-pane' },
            h('div', { className: 'ps2mc-list', role: 'listbox', tabIndex: 0, onKeyDown },
              parts.map(p => h(PartitionRow, { key: p.id, part: p, info: infos.get(p.id), selected: p.id === current?.id, onSelect: () => setSelected(p.id) })))),
          current ? h(Preview, { hdd, part: current, info: infos.get(current.id) }) : null)
        : h('p', { className: 'muted' }, 'No partitions on this disk.')) : null);
  }

  return (input: EditorInput) => h(DiskView, { path: input.resource });
}
