// The AI's device and media tools (server/src/mcp/studio.ts lists them): what is connected to the emulator — its
// storage slots (memory cards, hard disk) and what is in them, its expansion slots, the game — and changing that
// as Console Setup does (insert, eject, create, save, fit an accessory); and what is on a memory card or hard disk
// image, read through the console pack's media browsers (taking files and saves off, putting saves on).
// With Follow AI on, each shows the user the screen it changes: Console Setup, or the card's or disk's editor.

import { getSetting } from '../../platform/configuration';
import { fs } from '../../platform/fileSystem';
import { mediaBrowserFor, mediaBrowserNames, type MediaBrowser, type MediaListing } from '../../platform/mediaBrowsers';
import type { StorageSlot, TargetDescription } from '../console/cdp';
import { cdp, description, refreshDescription, status } from '../console/consoleService';
import { showSetup } from '../console/setupEditor';
import { activateFor } from '../packs/packService';
import { FOLLOW_SETTING } from './followAi';

type Args = Record<string, unknown>;

const text = (v: unknown): string | undefined => (typeof v === 'string' && v.trim() ? v.trim() : undefined);
const following = () => getSetting<boolean>(FOLLOW_SETTING) !== false;

export function sizeText(n: number): string {
  if (n >= 2 ** 30) { return `${+(n / 2 ** 30).toFixed(1)} GB`; }
  if (n >= 2 ** 20) { return `${+(n / 2 ** 20).toFixed(1)} MB`; }
  if (n >= 1024) { return `${+(n / 1024).toFixed(1)} KB`; }
  return `${n} bytes`;
}

const kindName = (kind: string) => kind.replace(/^STORAGE_KIND_/, '').toLowerCase().replace(/_/g, ' ');

/** Everything connected, as device_list answers it. */
export function formatDevices(d: TargetDescription, state: string): string {
  const lines = [`emulator: ${state} · ${d.system.name}${d.system.variant ? ` (${d.system.variant})` : ''}`];
  lines.push(d.game ? `game: ${d.game.title || '(untitled)'}${d.game.serial ? ` [${d.game.serial}]` : ''}${d.game.path ? ` — ${d.game.path}` : ''}` : 'game: none reported');
  lines.push('', 'storage slots (device_storage; media_list reads what is in them):');
  for (const s of d.storage) {
    const formats = s.formats.map(f => `${f.id}${f.extensions.length ? ` (${f.extensions.join(', ')})` : ' (a folder)'}${f.sizes.length > 1 ? ` sizes ${f.sizes.map(sizeText).join('/')}` : ''}`).join('; ');
    const now = s.current ? `${s.current.path || '(no file)'} · ${s.current.format} · ${sizeText(s.current.size)}${s.current.read_only ? ' · read only' : ''}` : 'empty';
    lines.push(`  ${s.id} — ${s.name} (${kindName(s.kind)}, ${s.hot_swap ? 'swaps while playing' : 'swap while stopped'}): ${now}`);
    lines.push(`    formats: ${formats || 'none'}${s.provided_by ? ` · provided by ${s.provided_by}` : ''}`);
  }
  if (!d.storage.length) { lines.push('  (none)'); }
  lines.push('', 'expansion slots (device_expansion):');
  for (const x of d.expansions) {
    const options = x.options.map(o => `${o.id}${o.id === x.current ? ' [fitted]' : ''}${o.requires_reset ? ' (needs a reset)' : ''}${o.adds_storage.length ? ` adds ${o.adds_storage.join(', ')}` : ''}`).join('; ');
    lines.push(`  ${x.id} — ${x.name}${x.location ? ` (${x.location})` : ''}: ${options || 'no options'}`);
  }
  if (!d.expansions.length) { lines.push('  (none)'); }
  lines.push('', `controller ports: ${d.input_ports.map(p => p.name).join(', ') || 'none'}`);
  return lines.join('\n');
}

/** A media listing as text. */
export function formatListing(l: MediaListing, browser: string): string {
  const lines = [`${l.title} (${browser})${l.notes?.length ? ` — ${l.notes.join(', ')}` : ''}`];
  for (const e of l.entries) {
    const facts = [e.kind, e.size !== undefined ? sizeText(e.size) : '', e.modified && e.modified.getTime() > 0 ? e.modified.toISOString().slice(0, 16).replace('T', ' ') : '', e.detail ?? ''].filter(Boolean);
    lines.push(`  ${e.name}  — ${facts.join(', ')}`);
  }
  if (!l.entries.length) { lines.push('  (empty)'); }
  return lines.join('\n');
}

function connected(): TargetDescription {
  const d = description();
  if (status().state !== 'connected' || !d) { throw new Error('No emulator is connected: start one from Studio (Run > Start Emulator) first.'); }
  return d;
}

function slotOf(d: TargetDescription, id: unknown): StorageSlot {
  const want = text(id);
  const slot = d.storage.find(s => s.id === want) ?? d.storage.find(s => s.name.toLowerCase() === want?.toLowerCase());
  if (!slot) { throw new Error(`No storage slot ${want ?? '(none given)'}: device_list names them (${d.storage.map(s => s.id).join(', ') || 'there are none'}).`); }
  return slot;
}

async function devices(): Promise<string> {
  if (status().state !== 'connected') { return `emulator: ${status().state} — nothing is connected. Start an emulator from Studio to see its memory cards, hard disk and accessories.`; }
  await refreshDescription();
  return formatDevices(connected(), status().state);
}

async function storage(args: Args): Promise<string> {
  const d = connected();
  const slot = slotOf(d, args.slot);
  const action = text(args.action);
  const path = text(args.path);
  switch (action) {
    case 'insert': {
      if (!path) { throw new Error('Insert what? Pass path: a file, or a folder for a folder card.'); }
      const type = (await fs.stat(path)).type;
      const folder = type === 'directory' ? slot.formats.find(f => !f.extensions.length) : undefined;
      if (type === 'directory' && !folder) { throw new Error(`${slot.name} takes files, not folders.`); }
      await cdp('Storage', 'Insert', { slot: slot.id, path, ...(folder ? { format: folder.id } : text(args.format) ? { format: text(args.format) } : {}) });
      break;
    }
    case 'create': {
      if (!path) { throw new Error('Create where? Pass path: the new file (or folder, with format "folder").'); }
      const format = slot.formats.find(f => f.id === text(args.format)) ?? slot.formats.find(f => f.extensions.length) ?? slot.formats[0];
      const size = typeof args.size === 'number' ? args.size : format?.sizes[0] ?? 0;
      await cdp('Storage', 'Create', { slot: slot.id, format: format?.id ?? '', size, path, insert: args.insert !== false });
      break;
    }
    case 'eject': await cdp('Storage', 'Eject', { slot: slot.id }); break;
    case 'flush': await cdp('Storage', 'Flush', { slot: slot.id }); break;
    default: throw new Error('action is insert, eject, create or flush.');
  }
  await refreshDescription();
  if (following()) { showSetup('storage'); }
  const now = description()?.storage.find(s => s.id === slot.id)?.current;
  const done = { insert: 'Inserted', create: 'Created', eject: 'Ejected', flush: 'Saved' }[action];
  return `${done}: ${slot.name} now holds ${now ? `${now.path || '(no file)'} (${now.format}, ${sizeText(now.size)})` : 'nothing'}.${!slot.hot_swap && action !== 'flush' ? ' This slot is read at boot: restart the game for it to see the change.' : ''}`;
}

async function expansion(args: Args): Promise<string> {
  const d = connected();
  const want = text(args.slot);
  const slot = d.expansions.find(x => x.id === want) ?? d.expansions.find(x => x.name.toLowerCase() === want?.toLowerCase());
  if (!slot) { throw new Error(`No expansion slot ${want ?? '(none given)'}: device_list names them.`); }
  const option = slot.options.find(o => o.id === text(args.option));
  if (!option) { throw new Error(`${slot.name} takes ${slot.options.map(o => o.id).join(', ')}.`); }
  const reply = await cdp<{ pending_reset?: boolean }>('Expansions', 'Set', { slot: slot.id, option: option.id });
  await refreshDescription();
  if (following()) { showSetup('accessories'); }
  return `${slot.name}: ${option.name} fitted.${reply?.pending_reset ? ' It takes effect after a reset.' : ''}`;
}

/** The medium a media tool works on: a path, or "slot:<id>" for what is in an emulator slot (saved first). */
async function medium(args: Args): Promise<{ path: string; type: 'file' | 'directory'; browser: MediaBrowser; slot?: StorageSlot }> {
  let path = text(args.path);
  let slot: StorageSlot | undefined;
  const d = status().state === 'connected' ? description() : null;
  if (path?.toLowerCase().startsWith('slot:')) {
    if (!d) { throw new Error('No emulator is connected, so there are no slots: pass a file or folder path.'); }
    slot = slotOf(d, path.slice(5));
    if (!slot.current?.path) { throw new Error(`${slot.name} is empty.`); }
    path = slot.current.path;
  } else if (path && d) {
    slot = d.storage.find(s => s.current?.path?.toLowerCase() === path!.toLowerCase());
  }
  if (!path) { throw new Error('Which medium? Pass path: a memory card (.ps2 or a folder card), a hard disk image, or slot:<id> (device_list).'); }
  // What the emulator holds in memory goes to the file first, so the file shows what the game sees now.
  if (slot) { await cdp('Storage', 'Flush', { slot: slot.id }).catch(() => undefined); }
  const type = (await fs.stat(path)).type === 'directory' ? 'directory' : 'file';
  await activateFor('onMediaBrowse');
  const browser = await mediaBrowserFor(path, type);
  if (!browser) {
    const known = mediaBrowserNames();
    throw new Error(`Nothing here reads ${path}${known.length ? ` (it reads: ${known.join('; ')})` : ' (no console pack offers a media reader)'}.`);
  }
  return { path, type, browser, slot };
}

const innerPath = (v: unknown) => String(v ?? '').split(/[\\/]/).map(p => p.trim()).filter(Boolean);

async function mediaList(args: Args): Promise<string> {
  const { path, browser } = await medium(args);
  const listing = await browser.list(path, innerPath(args.inner));
  if (following()) { browser.open?.(path); }
  return formatListing(listing, browser.name);
}

async function mediaExtract(args: Args): Promise<string> {
  const { path, browser } = await medium(args);
  const inner = innerPath(args.inner);
  const { bytes, name } = await browser.read(path, inner);
  const to = text(args.to);
  if (!to) {
    // A small text file is answered in place; anything else needs somewhere to go.
    const printable = bytes.length <= 16384 && bytes.every(b => b === 9 || b === 10 || b === 13 || (b >= 32 && b < 127));
    if (printable) { return `${name} (${bytes.length} bytes):\n${new TextDecoder().decode(bytes)}`; }
    throw new Error(`${name} is ${sizeText(bytes.length)} of binary: pass to (a file path, or a folder to put ${name} in).`);
  }
  let target = to;
  try {
    if ((await fs.stat(to)).type === 'directory') { target = `${to.replace(/[\\/]+$/, '')}${to.includes('\\') ? '\\' : '/'}${name}`; }
  } catch { /* a new file */ }
  await fs.write(target, bytes, { create: true });
  return `Wrote ${name} (${sizeText(bytes.length)}) to ${target}.`;
}

async function mediaChange(args: Args, change: 'import' | 'delete'): Promise<string> {
  const { path, browser, slot } = await medium(args);
  if (slot && status().state === 'connected') {
    throw new Error(`${path} is in ${slot.name} of the running emulator, which keeps its own copy and would write over the change: eject it (device_storage eject), change it, then insert it again.`);
  }
  if (change === 'import') {
    if (!browser.importSave) { throw new Error(`${browser.name} does not take saves.`); }
    const from = text(args.from);
    if (!from) { throw new Error('Import what? Pass from: a save file (.psu, .max, .cbs, .psv, .xps/.sps...).'); }
    const name = await browser.importSave(path, (await fs.read(from)).bytes, { overwrite: !!args.overwrite });
    if (following()) { browser.open?.(path); }
    return `Put ${name} on ${path}.`;
  }
  if (!browser.deleteSave) { throw new Error(`${browser.name} cannot delete saves.`); }
  const save = text(args.save);
  if (!save) { throw new Error('Delete which save? Pass save: its folder name (media_list shows them).'); }
  await browser.deleteSave(path, save);
  if (following()) { browser.open?.(path); }
  return `Deleted ${save} from ${path}.`;
}

export const DEVICE_TOOLS = new Set(['device_list', 'device_storage', 'device_expansion', 'media_list', 'media_extract', 'media_import', 'media_delete']);

/** Runs one device or media tool. */
export async function runDeviceTool(tool: string, args: Args): Promise<string> {
  switch (tool) {
    case 'device_list': return devices();
    case 'device_storage': return storage(args);
    case 'device_expansion': return expansion(args);
    case 'media_list': return mediaList(args);
    case 'media_extract': return mediaExtract(args);
    case 'media_import': return mediaChange(args, 'import');
    case 'media_delete': return mediaChange(args, 'delete');
    default: throw new Error(`No device tool ${tool}.`);
  }
}
