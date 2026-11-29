// The PS2's cheat code formats, for Convert Cheat Codes: raw codes and CodeBreaker's v1 and v7 encryption.

import type { CheatFormat } from '../../../../web/src/platform/cheats';
import { decryptCodeList, detectCodeBreaker, encryptCodeList } from './codebreaker';

export const PS2_CHEAT_FORMATS: CheatFormat[] = [
  {
    id: 'ps2.raw', console: 'ps2', name: 'Raw (unencrypted)', raw: true,
    description: 'Address and value as the game sees them: 2096F5B8 000000BE.',
    toRaw: text => text, fromRaw: text => text,
    detect: text => (detectCodeBreaker(text) === 'raw' ? 0.5 : 0),
  },
  {
    id: 'ps2.cb1', console: 'ps2', name: 'CodeBreaker v1-v6',
    description: 'Each code encrypted on its own. Decrypting also reads raw and v7 codes in the same list.',
    toRaw: decryptCodeList, fromRaw: text => encryptCodeList(text, 'v1'),
    detect: text => (detectCodeBreaker(text) === 'v1' ? 0.7 : 0),
  },
  {
    id: 'ps2.cb7', console: 'ps2', name: 'CodeBreaker v7+',
    description: 'Keyed by a BEEFC0DE code; each game starts with the common key B4336FA9 4DFEFB79 (BEEFC0DE 00000000).',
    toRaw: decryptCodeList, fromRaw: text => encryptCodeList(text, 'v7'),
    detect: text => (detectCodeBreaker(text) === 'v7' ? 0.9 : 0),
  },
];
