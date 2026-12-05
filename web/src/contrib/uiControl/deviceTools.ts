// The AI's device tools (server/src/mcp/studio.ts lists them), the same for every console: what is connected to the
// emulator — its storage slots and the media in them, its expansion slots, the game — and changing that as Console
// Setup does (insert, eject, create, save, fit an accessory). With Follow AI on, each shows the user Console Setup.
// What is on save media (a memory card's saves, a hard disk's files) is the console's own MCP server's: for the PS2,
// ps2 mcp's ps2_card_* and ps2_hdd_* tools.

import { getSetting } from '../../platform/configuration';
import { fs } from '../../platform/fileSystem';
import type { StorageSlot, TargetDescription } from '../console/cdp';
import { cdp, description, refreshDescription, status } from '../console/consoleService';
import { showSetup } from '../console/setupEditor';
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
  lines.push('', 'storage slots (device_storage; the console\'s own MCP server reads what is on them):');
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

export const DEVICE_TOOLS = new Set(['device_list', 'device_storage', 'device_expansion']);

/** Runs one device tool. */
export async function runDeviceTool(tool: string, args: Args): Promise<string> {
  switch (tool) {
    case 'device_list': return devices();
    case 'device_storage': return storage(args);
    case 'device_expansion': return expansion(args);
    default: throw new Error(`No device tool ${tool}.`);
  }
}
