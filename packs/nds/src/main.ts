// The Nintendo DS pack's script: loaded when a DS emulator connects, a DS workspace opens, or Convert Cheat Codes
// opens. It brings the DS's cheat formats (cheats/).
// Built into ../main.js by `npm run build:packs` in web/.

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { NDS_CHEAT_FORMATS } from './cheats/formats';

export async function activate(api: PackApi): Promise<void> {
  for (const format of NDS_CHEAT_FORMATS) { api.cheats.registerFormat(format); }
}
