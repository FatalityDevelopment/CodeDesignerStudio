// The DS's cheat code formats for Convert Cheat Codes and the Cheat Manager: Action Replay DS (also sold and listed
// as "GameShark"), CodeBreaker DS and raw codes, converted format to format (codes.ts).

import type { CheatFormat } from '../../../../web/src/platform/cheats';
import { convertDs, detectDs, rawWrite, type DsFormat } from './codes';

const FORMATS: Array<{ id: DsFormat; name: string; description: string }> = [
  { id: 'raw', name: 'Raw', description: 'Plain writes (0 8-bit, 1 16-bit, 2 32-bit) and D tests, as CodeBreaker DS writes them, unencrypted.' },
  { id: 'ar', name: 'Action Replay DS / GameShark', description: 'Action Replay DS codes (0 32-bit, 1 16-bit, 2 8-bit, 3-A tests, B pointers, D2 ends). GameShark DS lists use the same codes.' },
  { id: 'cb', name: 'CodeBreaker DS (unencrypted)', description: 'CodeBreaker DS codes after a 8000YYYY game line. Encrypted lists (game line 0000YYYY) cannot be read.' },
];

const formatOf = (id: string): DsFormat => id.replace(/^nds\./, '') as DsFormat;

export const NDS_CHEAT_FORMATS: CheatFormat[] = FORMATS.map(f => ({
  id: `nds.${f.id}`,
  console: 'nds',
  name: f.name,
  description: f.description,
  raw: f.id === 'raw',
  write: f.id === 'raw' ? rawWrite : undefined,
  convert: (text, toId) => convertDs(text, f.id, formatOf(toId)),
  detect: text => detectDs(text)[f.id],
}));
