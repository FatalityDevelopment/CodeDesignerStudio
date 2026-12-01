// The PS2 memory card editor: a card's saves (a .ps2 image, or a folder card as PCSX2 keeps them) with their 3D icons, titles, sizes and dates, a preview of the
// selected save as the PS2 browser shows it, export and import as .psu, delete, and formatting a blank card. While
// the card is in a running emulator's slot, the file is what was last saved and edits wait for the card to be ejected
// (the emulator would write its own copy over them).

import type { ReactNode } from 'react';
import type { EditorInput } from '../../../web/src/workbench/editors';
import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { parseIcon, parseIconSys, type IconModel, type IconSys } from './icon';
import { IconStage, type IconView } from './iconRenderer';
import { FolderCard, ImageCard, type CardFiles, type CardSource } from './cardSource';
import { iconSysTitle, MemoryCard, MemoryCardError, type Save } from './memcard';

export const MEMORY_CARD_EDITOR = 'ps2.memoryCard';
const ECC_SIZE = 8_650_752;

function size(n: number): string {
  if (n >= 1024 * 1024) { return `${(n / 1024 / 1024).toFixed(2).replace(/\.?0+$/, '')} MB`; }
  return `${Math.ceil(n / 1024)} KB`;
}

function folderOf(path: string): string {
  return path.replace(/[\\/][^\\/]*$/, '');
}

function sep(path: string): string {
  return path.includes('\\') ? '\\' : '/';
}

/** What a save shows: its icon.sys and models (each may be missing or broken). */
interface SaveIcons {
  sys?: IconSys;
  models: { normal?: IconModel; copy?: IconModel; delete?: IconModel };
  /** Why there is no icon, when there is none. */
  problem?: string;
}

/** Reads a save's icon.sys and the models it names; a model named twice is read once. */
function iconsOf(read: (file: string) => Uint8Array): SaveIcons {
  let sys: IconSys;
  try { sys = parseIconSys(read('icon.sys'), iconSysTitle); } catch (err) { return { models: {}, problem: (err as Error).message }; }
  const loaded = new Map<string, IconModel | undefined>();
  const model = (file: string) => {
    if (!file) { return undefined; }
    if (!loaded.has(file.toLowerCase())) {
      try { loaded.set(file.toLowerCase(), parseIcon(read(file))); } catch { loaded.set(file.toLowerCase(), undefined); }
    }
    return loaded.get(file.toLowerCase());
  };
  const models = { normal: model(sys.iconFiles.normal), copy: model(sys.iconFiles.copy), delete: model(sys.iconFiles.delete) };
  return { sys, models, problem: models.normal ? undefined : `${sys.iconFiles.normal || 'The icon'} is not in the save (the console's own icon).` };
}

export function memoryCardEditor(api: PackApi): (input: EditorInput) => ReactNode {
  const { React, h } = api;
  const files: CardFiles = { read: api.files.read, write: api.files.write, list: api.files.list, mkdir: api.files.mkdir, delete: api.files.delete };
  let stage: IconStage | null | undefined;
  /** The one WebGL stage every icon on the page is drawn with; null when WebGL is not available. */
  const stageOf = () => {
    if (stage === undefined) {
      try { stage = new IconStage(); } catch { stage = null; }
    }
    return stage;
  };

  /** The emulator slot the card is in, if an emulator is running with it. */
  function insertedIn(path: string) {
    if (api.target.status().state !== 'connected') { return undefined; }
    return api.target.description()?.storage.find(s => s.current?.path?.toLowerCase() === path.toLowerCase());
  }

  /** A canvas the stage draws an icon into; a save icon codicon when there is nothing to draw. */
  function Icon({ view, className }: { view: IconView; className: string }) {
    const ref = React.useRef<HTMLCanvasElement>(null);
    const s = view.model || view.background ? stageOf() : null;
    React.useEffect(() => (ref.current && s ? s.show(ref.current, view) : undefined), [s, view.model, view.sys, view.background]);
    if (!s) { return h('div', { className: `${className} ps2mc-noicon` }, h('span', { className: 'codicon codicon-save' })); }
    return h('canvas', { ref, className });
  }

  function SaveRow({ save, icons, selected, onSelect }: { save: Save; icons?: SaveIcons; selected: boolean; onSelect: () => void }) {
    const view = React.useMemo(() => ({ model: icons?.models.normal, sys: icons?.sys }), [icons]);
    const title = icons?.sys?.title;
    return h('div', { className: `ps2mc-save${selected ? ' selected' : ''}`, onClick: onSelect, role: 'option', 'aria-selected': selected },
      h(Icon, { view, className: 'ps2mc-thumb' }),
      h('div', { className: 'ps2mc-save-text' },
        h('div', { className: 'ps2mc-title' }, title || save.name),
        h('div', { className: 'muted ps2mc-folder' }, title ? save.name : '')),
      h('div', { className: 'ps2mc-save-meta muted' },
        h('div', null, size(save.sizeOnCard)),
        h('div', null, save.modified.getTime() ? save.modified.toLocaleDateString() : '')));
  }

  function Preview({ save, icons, busy, act }: {
    save: Save; icons?: SaveIcons; busy: boolean; act: (what: 'export' | 'delete', save: Save) => void;
  }) {
    const [which, setWhich] = React.useState<'normal' | 'copy' | 'delete'>('normal');
    React.useEffect(() => setWhich('normal'), [save.name]);
    const sys = icons?.sys;
    const files = sys?.iconFiles;
    const variants = files ? (['normal', 'copy', 'delete'] as const).filter((k, i, all) =>
      icons?.models[k] && all.findIndex(o => files[o].toLowerCase() === files[k].toLowerCase()) === i) : [];
    const view = React.useMemo(() => ({ model: icons?.models[which] ?? icons?.models.normal, sys, background: true }), [icons, which, sys]);
    const titleLines = sys?.title ? [sys.title] : [save.name];
    return h('div', { className: 'ps2mc-preview' },
      h('div', { className: 'ps2mc-stage' },
        h(Icon, { view, className: 'ps2mc-stage-canvas' }),
        !icons?.models.normal ? h('div', { className: 'ps2mc-stage-note muted' }, icons?.problem ?? 'No icon.sys in this save.') : null),
      variants.length > 1 ? h('div', { className: 'ps2mc-variants', role: 'tablist' }, variants.map(k =>
        h('button', { key: k, role: 'tab', 'aria-selected': which === k, className: `ps2mc-variant${which === k ? ' active' : ''}`, onClick: () => setWhich(k) },
          k === 'normal' ? 'List' : k === 'copy' ? 'Copy' : 'Delete'))) : null,
      h('div', { className: 'ps2mc-preview-title' }, titleLines.map(l => h('div', { key: l }, l))),
      h('div', { className: 'muted ps2mc-folder' }, save.name),
      h('dl', { className: 'ps2mc-details' },
        h('dt', null, 'Size'), h('dd', null, size(save.sizeOnCard)),
        h('dt', null, 'Created'), h('dd', null, save.created.getTime() ? save.created.toLocaleString() : '—'),
        h('dt', null, 'Modified'), h('dd', null, save.modified.getTime() ? save.modified.toLocaleString() : '—')),
      h('div', { className: 'ps2mc-preview-actions' },
        h('button', { className: 'button secondary', disabled: busy, onClick: () => act('export', save) }, 'Export…'),
        h('button', { className: 'button secondary', disabled: busy, onClick: () => act('delete', save) }, 'Delete')),
      h('table', { className: 'ps2mc-files' },
        h('thead', null, h('tr', null, h('th', null, 'File'), h('th', { className: 'ps2mc-num' }, 'Bytes'))),
        h('tbody', null, save.files.map(f => h('tr', { key: f.name },
          h('td', null, h('code', null, f.name)), h('td', { className: 'ps2mc-num' }, f.size.toLocaleString()))))));
  }

  function CardView({ path }: { path: string }) {
    const [card, setCard] = React.useState<CardSource | null>(null);
    const [fileSize, setFileSize] = React.useState(0);
    const [problem, setProblem] = React.useState<{ message: string; unformatted: boolean } | null>(null);
    const [busy, setBusy] = React.useState(false);
    const [selected, setSelected] = React.useState<string | null>(null);
    const [filter, setFilter] = React.useState('');

    const load = async () => {
      try {
        if ((await api.files.stat(path)).type === 'directory') {
          setCard(await FolderCard.open(path, files));
        } else {
          const bytes = await api.files.read(path);
          setFileSize(bytes.length);
          setCard(new ImageCard(new MemoryCard(bytes), path, files));
        }
        setProblem(null);
      } catch (err) {
        setCard(null);
        setProblem({ message: (err as Error).message, unformatted: /not formatted/.test((err as Error).message) });
      }
    };
    React.useEffect(() => { void load(); }, [path]);

    const slot = insertedIn(path);
    const saves = React.useMemo(() => card?.saves() ?? [], [card]);
    const icons = React.useMemo(() => new Map(saves.map(s => [s.name, iconsOf(file => card!.readFile(s.name, file))] as const)), [card, saves]);
    const shown = saves.filter(s => {
      const q = filter.trim().toLowerCase();
      return !q || s.name.toLowerCase().includes(q) || (icons.get(s.name)?.sys?.title ?? '').toLowerCase().includes(q);
    });
    const current = saves.find(s => s.name === selected) ?? shown[0];
    const titleOf = (s: Save) => icons.get(s.name)?.sys?.title || s.name;

    /** Runs a change and writes the card back, unless an emulator holds it. */
    const change = async (work: () => Promise<boolean | void>) => {
      if (insertedIn(path)) { api.notifications.warn('Eject the card in Console Setup first: the running emulator would write its own copy over the change.'); return; }
      setBusy(true);
      try {
        if ((await work()) !== false) { await load(); }
      } catch (err) {
        api.notifications.error(err instanceof MemoryCardError ? err.message : `The memory card: ${(err as Error).message}`);
      } finally { setBusy(false); }
    };

    const act = (what: 'export' | 'delete', save: Save) => {
      if (what === 'export') {
        void (async () => {
          const target = await api.input.file({
            title: `Export ${save.name}`, save: true, key: 'ps2.psu', filters: [{ label: 'PS2 saves', extensions: ['psu'] }],
            defaultPath: `${folderOf(path)}${sep(path)}${save.name}.psu`,
          });
          if (!target) { return; }
          await api.files.write(target, card!.exportPsu(save.name));
          api.notifications.info(`Exported ${titleOf(save)} to ${target}.`);
        })().catch(err => api.notifications.error((err as Error).message));
        return;
      }
      void change(async () => {
        if (!(await api.input.confirm(`Delete ${titleOf(save)} from this card?`, save.name, 'Delete'))) { return false; }
        await card!.deleteSave(save.name);
      });
    };

    const importPsu = () => void change(async () => {
      const source = await api.input.file({ title: 'Import a PS2 save', key: 'ps2.psu', filters: [{ label: 'PS2 saves', extensions: ['psu'] }] });
      if (!source) { return false; }
      const bytes = await api.files.read(source);
      let name: string;
      try { name = await card!.importPsu(bytes); } catch (err) {
        if (!(err instanceof MemoryCardError) || !/already on this card/.test(err.message)) { throw err; }
        if (!(await api.input.confirm(`${err.message} Replace it?`, undefined, 'Replace'))) { return false; }
        name = await card!.importPsu(bytes, { overwrite: true });
      }
      setSelected(name);
      api.notifications.info(`Imported ${name}.`);
    });

    const format = () => void change(async () => {
      if (!(await api.input.confirm('Format this memory card?', 'Everything on it is erased.', 'Format'))) { return false; }
      await api.files.write(path, MemoryCard.format({ ecc: fileSize === 0 || fileSize >= ECC_SIZE }));
    });

    /** Up and down move the selection through the list. */
    const onKeyDown = (e: { key: string; preventDefault(): void }) => {
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') { return; }
      const i = shown.findIndex(s => s.name === current?.name);
      const next = shown[Math.max(0, Math.min(shown.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
      if (next) { setSelected(next.name); e.preventDefault(); }
    };

    const space = card?.space();
    return h('div', { className: 'ps2mc' },
      h('div', { className: 'ps2mc-header' },
        h('h1', null, path.split(/[\\/]/).pop()),
        h('span', { className: 'muted' }, space
          ? [`PS2 memory card`, `${saves.length} save${saves.length === 1 ? '' : 's'}`, `${size(space.total - space.free)} used`, `${size(space.free)} free`, ...card!.notes()].join(' · ')
          : 'PS2 memory card'),
        h('span', { className: 'spacer' }),
        card ? h('button', { className: 'button', disabled: busy || !!slot, onClick: importPsu }, 'Import .psu…') : null,
        h('button', { className: 'button secondary', disabled: busy, onClick: () => void load() }, 'Reload')),
      space ? h('div', { className: 'ps2mc-space', title: `${size(space.total - space.free)} of ${size(space.total)}` },
        h('div', { style: { width: `${((space.total - space.free) / space.total) * 100}%` } })) : null,
      slot ? h('div', { className: 'chat-notice' },
        h('span', { className: 'codicon codicon-info' }),
        h('span', null, `In ${slot.name} of the running emulator. This is the file as last saved; to change it, eject the card first.`),
        h('button', { className: 'link-button', onClick: () => void api.target.call('Storage', 'Flush', { slot: slot.id }).then(load) }, 'Save Now and Reload'),
        h('button', { className: 'link-button', onClick: () => void api.target.call('Storage', 'Eject', { slot: slot.id }).then(load) }, 'Eject')) : null,
      problem ? h('div', { className: 'account-card' },
        h('p', null, problem.message),
        problem.unformatted ? h('p', null,
          h('button', { className: 'button', disabled: busy || !!slot, onClick: format }, 'Format'),
          h('span', { className: 'muted' }, ' or let the game or the PS2 browser format it.')) : null) : null,
      card ? (saves.length
        ? h('div', { className: 'ps2mc-body' },
          h('div', { className: 'ps2mc-list-pane' },
            h('input', { className: 'input ps2mc-filter', placeholder: 'Filter saves', value: filter, onChange: (e: { target: { value: string } }) => setFilter(e.target.value) }),
            h('div', { className: 'ps2mc-list', role: 'listbox', tabIndex: 0, onKeyDown },
              shown.map(s => h(SaveRow, { key: s.name, save: s, icons: icons.get(s.name), selected: s.name === current?.name, onSelect: () => setSelected(s.name) })),
              shown.length ? null : h('p', { className: 'muted ps2mc-empty' }, 'No saves match.'))),
          current ? h(Preview, { save: current, icons: icons.get(current.name), busy: busy || !!slot, act }) : null)
        : h('p', { className: 'muted' }, 'No saves on this card.')) : null);
  }

  return (input: EditorInput) => h(CardView, { path: input.resource });
}
