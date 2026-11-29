// The PS2 memory card editor: a .ps2 card's saves (titles from their icon.sys), sizes and dates, with export and
// import as .psu, delete, and formatting a blank card. While the card is in a running emulator's slot, the file is
// what was last saved and edits wait for the card to be ejected (the emulator would write its own copy over them).

import type { ReactNode } from 'react';
import type { EditorInput } from '../../../web/src/workbench/editors';
import type { PackApi } from '../../../web/src/contrib/packs/packService';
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

export function memoryCardEditor(api: PackApi): (input: EditorInput) => ReactNode {
  const { React, h } = api;

  /** The emulator slot the card is in, if an emulator is running with it. */
  function insertedIn(path: string) {
    if (api.target.status().state !== 'connected') { return undefined; }
    return api.target.description()?.storage.find(s => s.current?.path?.toLowerCase() === path.toLowerCase());
  }

  function SaveRow({ save, title, busy, act }: { save: Save; title?: string; busy: boolean; act: (what: 'export' | 'delete', save: Save) => void }) {
    const [open, setOpen] = React.useState(false);
    return h(React.Fragment, null,
      h('tr', { className: 'ps2mc-row', onClick: () => setOpen(!open) },
        h('td', null, h('span', { className: `codicon codicon-${open ? 'chevron-down' : 'chevron-right'}` })),
        h('td', null, h('div', { className: 'ps2mc-title' }, title ?? save.name), title ? h('div', { className: 'muted ps2mc-folder' }, save.name) : null),
        h('td', { className: 'ps2mc-num' }, size(save.sizeOnCard)),
        h('td', null, save.modified.getTime() ? save.modified.toLocaleString() : ''),
        h('td', { className: 'ps2mc-actions', onClick: (e: { stopPropagation(): void }) => e.stopPropagation() },
          h('button', { className: 'button secondary', disabled: busy, onClick: () => act('export', save) }, 'Export…'),
          h('button', { className: 'button secondary', disabled: busy, onClick: () => act('delete', save) }, 'Delete'))),
      open ? save.files.map(f => h('tr', { key: f.name, className: 'ps2mc-file' },
        h('td', null), h('td', null, h('code', null, f.name)), h('td', { className: 'ps2mc-num' }, f.size.toLocaleString()), h('td', { colSpan: 2 }))) : null);
  }

  function CardView({ path }: { path: string }) {
    const [card, setCard] = React.useState<MemoryCard | null>(null);
    const [fileSize, setFileSize] = React.useState(0);
    const [problem, setProblem] = React.useState<{ message: string; unformatted: boolean } | null>(null);
    const [busy, setBusy] = React.useState(false);

    const load = async () => {
      try {
        const bytes = await api.files.read(path);
        setFileSize(bytes.length);
        setCard(new MemoryCard(bytes));
        setProblem(null);
      } catch (err) {
        setCard(null);
        setProblem({ message: (err as Error).message, unformatted: /not formatted/.test((err as Error).message) });
      }
    };
    React.useEffect(() => { void load(); }, [path]);

    const slot = insertedIn(path);
    const titles = React.useMemo(() => new Map((card?.saves() ?? []).map(s => {
      try { return [s.name, iconSysTitle(card!.readFile(s.name, 'icon.sys'))] as const; } catch { return [s.name, undefined] as const; }
    })), [card]);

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
          api.notifications.info(`Exported ${titles.get(save.name) ?? save.name} to ${target}.`);
        })().catch(err => api.notifications.error((err as Error).message));
        return;
      }
      void change(async () => {
        if (!(await api.input.confirm(`Delete ${titles.get(save.name) ?? save.name} from this card?`, save.name, 'Delete'))) { return false; }
        card!.deleteSave(save.name);
        await api.files.write(path, card!.image);
      });
    };

    const importPsu = () => void change(async () => {
      const source = await api.input.file({ title: 'Import a PS2 save', key: 'ps2.psu', filters: [{ label: 'PS2 saves', extensions: ['psu'] }] });
      if (!source) { return false; }
      const bytes = await api.files.read(source);
      let name: string;
      try { name = card!.importPsu(bytes); } catch (err) {
        if (!(err instanceof MemoryCardError) || !/already on this card/.test(err.message)) { throw err; }
        if (!(await api.input.confirm(`${err.message} Replace it?`, undefined, 'Replace'))) { return false; }
        name = card!.importPsu(bytes, { overwrite: true });
      }
      await api.files.write(path, card!.image);
      api.notifications.info(`Imported ${name}.`);
    });

    const format = () => void change(async () => {
      if (!(await api.input.confirm('Format this memory card?', 'Everything on it is erased.', 'Format'))) { return false; }
      await api.files.write(path, MemoryCard.format({ ecc: fileSize === 0 || fileSize >= ECC_SIZE }));
    });

    const space = card?.space();
    const saves = card?.saves() ?? [];
    return h('div', { className: 'accounts' }, h('div', { className: 'accounts-inner wide' },
      h('div', { className: 'mcp-title' },
        h('h1', null, path.split(/[\\/]/).pop()),
        h('span', { className: 'muted' }, space
          ? `PS2 memory card · ${size(space.total - space.free)} used · ${size(space.free)} free${card!.hasEcc ? '' : ' · no ECC'}`
          : 'PS2 memory card'),
        h('span', { className: 'spacer' }),
        card ? h('button', { className: 'button', disabled: busy || !!slot, onClick: importPsu }, 'Import .psu…') : null,
        h('button', { className: 'button secondary', disabled: busy, onClick: () => void load() }, 'Reload')),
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
        ? h('table', { className: 'ps2mc-table' },
          h('thead', null, h('tr', null, h('th', null), h('th', null, 'Save'), h('th', { className: 'ps2mc-num' }, 'Size'), h('th', null, 'Modified'), h('th', null))),
          h('tbody', null, saves.map(s => h(SaveRow, { key: s.name, save: s, title: titles.get(s.name), busy: busy || !!slot, act }))))
        : h('p', { className: 'muted' }, 'No saves on this card.')) : null));
  }

  return (input: EditorInput) => h(CardView, { path: input.resource });
}
