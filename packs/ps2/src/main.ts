// The PlayStation 2 pack's script: loaded when a PS2 emulator connects, a PS2 workspace opens, a .ps2 memory card
// is opened, or Convert Cheat Codes opens. It brings the memory card editor and the PS2's cheat formats.
// Built into ../main.js by `npm run build:packs` in web/.

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { PS2_CHEAT_FORMATS } from './cheats/formats';
import { MEMORY_CARD_EDITOR, memoryCardEditor } from './memoryCardEditor';

export function activate(api: PackApi): void {
  const style = document.createElement('link');
  style.rel = 'stylesheet';
  style.href = api.pack.url('ps2.css');
  document.head.append(style);
  api.subscribe(() => style.remove());

  api.editors.registerType({ typeId: MEMORY_CARD_EDITOR, render: memoryCardEditor(api) });
  for (const format of PS2_CHEAT_FORMATS) { api.cheats.registerFormat(format); }
  api.commands.register({
    id: 'ps2.openMemoryCard', title: 'Open Memory Card…', category: 'PS2',
    run: async () => {
      const path = await api.input.file({ title: 'Open a PS2 memory card', key: 'ps2.memoryCard', filters: [{ label: 'PS2 memory cards', extensions: ['ps2'] }] });
      if (path) {
        api.editors.open({ typeId: MEMORY_CARD_EDITOR, resource: path, title: path.split(/[\\/]/).pop() ?? path, icon: 'save', description: path });
      }
    },
  });
}
