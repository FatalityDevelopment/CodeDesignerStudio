// The Xbox pack's script: loaded when an Xbox emulator connects, an Xbox workspace opens, or Convert Cheat Codes
// opens. It brings the Xbox's cheat format (cheats/).
// Built into ../main.js by `npm run build:packs` in web/.

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { XBOX_CHEAT_FORMATS } from './cheats/formats';

export async function activate(api: PackApi): Promise<void> {
  for (const format of XBOX_CHEAT_FORMATS) { api.cheats.registerFormat(format); }
}
