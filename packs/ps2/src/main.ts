// The PlayStation 2 pack's script: loaded when a PS2 emulator connects, a PS2 workspace opens, a .ps2 memory card
// or HDD image is opened, or Convert Cheat Codes opens. It brings the memory card editor (card images and folder
// cards), the hard disk image browser, the PS2's cheat formats, names for IOP module code wherever a game loads it,
// and readers of the cards and disks for the AI's media tools.
// Built into ../main.js by `npm run build:packs` in web/.

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { PS2_CHEAT_FORMATS } from './cheats/formats';
import { followIopModules } from './iopModules';
import { HDD_EDITOR, hddEditor } from './hddEditor';
import { MEMORY_CARD_EDITOR, memoryCardEditor } from './memoryCardEditor';
import { mediaBrowsers } from './media';

export async function activate(api: PackApi): Promise<void> {
  const style = document.createElement('link');
  style.rel = 'stylesheet';
  style.href = api.pack.url('ps2.css');
  document.head.append(style);
  api.subscribe(() => style.remove());

  api.editors.registerType({ typeId: MEMORY_CARD_EDITOR, render: memoryCardEditor(api) });
  api.editors.registerType({ typeId: HDD_EDITOR, render: hddEditor(api) });
  for (const format of PS2_CHEAT_FORMATS) { api.cheats.registerFormat(format); }
  for (const browser of mediaBrowsers(api)) { api.media.registerBrowser(browser); }
  try { await followIopModules(api); }
  catch (err) { api.notifications.warn(`IOP module labels are off: ${(err as Error).message}`); }
  const openCard = (path: string) =>
    api.editors.open({ typeId: MEMORY_CARD_EDITOR, resource: path, title: path.split(/[\\/]/).filter(Boolean).pop() ?? path, icon: 'save', description: path });
  api.commands.register({
    id: 'ps2.openMemoryCard', title: 'Open Memory Card…', category: 'PS2',
    run: async () => {
      const path = await api.input.file({ title: 'Open a PS2 memory card', key: 'ps2.memoryCard', filters: [{ label: 'PS2 memory cards', extensions: ['ps2'] }] });
      if (path) { openCard(path); }
    },
  });
  api.commands.register({
    id: 'ps2.openMemoryCardFolder', title: 'Open Memory Card Folder…', category: 'PS2',
    run: async () => {
      const path = await api.input.file({ title: 'Open a PS2 folder memory card', key: 'ps2.memoryCard', folders: true });
      if (path) { openCard(path); }
    },
  });
  api.commands.register({
    id: 'ps2.openHardDisk', title: 'Open Hard Disk Image…', category: 'PS2',
    run: async () => {
      const path = await api.input.file({ title: 'Open a PS2 hard disk image', key: 'ps2.hdd', filters: [{ label: 'PS2 hard disk images', extensions: ['raw', 'img'] }] });
      if (path) {
        api.editors.open({ typeId: HDD_EDITOR, resource: path, title: path.split(/[\\/]/).pop() ?? path, icon: 'server', description: path });
      }
    },
  });
}
