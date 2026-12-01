// The PS2's cheat code formats for Convert Cheat Codes: every device and encryption omniconvert knows (raw for each
// device, Action Replay 1/2 and MAX, CodeBreaker, GameShark/Xploder), converted device to device (omni/engine.ts).

import type { CheatFormat, CheatOption } from '../../../../web/src/platform/cheats';
import { convertPs2Codes, detectPs2Format, PS2_FORMATS, type ConvertOptions } from './omni/engine';

const ARMAX_OPTIONS: CheatOption[] = [
  { id: 'armaxGameId', label: 'AR MAX game id', kind: 'hex', default: 0x1b00, help: 'For new verifier lines (13 bits). Read from the codes when converting from AR MAX.' },
  {
    id: 'armaxRegion', label: 'AR MAX region', kind: 'select', default: 0,
    choices: [{ value: 0, label: 'USA' }, { value: 1, label: 'PAL' }, { value: 2, label: 'Japan' }],
  },
];

const GS3_KEY: CheatOption[] = [{
  id: 'gs3Key', label: 'GameShark key', kind: 'select', default: 4,
  choices: [1, 2, 3, 4].map(k => ({ value: k, label: `Key ${k}` })), help: 'Key 4 is the one in public use.',
}];

const OPTIONS: Record<string, CheatOption[]> = {
  'ps2.armax': ARMAX_OPTIONS,
  'ps2.maxraw': [
    ...ARMAX_OPTIONS,
    { id: 'maxRawHasVerifier', label: 'Raw AR MAX cheats start with their verifier', kind: 'boolean', default: false },
  ],
  'ps2.gs3': GS3_KEY,
  'ps2.gs5': GS3_KEY,
  'ps2.ar2': [{ id: 'ar2Seed', label: 'Action Replay v2 seed', kind: 'hex', default: 0x05100518, help: 'Goes in the DEADFACE key code.' }],
};

/**
 * Raw codes writing bytes to EE memory: a 32-bit write (2aaaaaaa vvvvvvvv) for each whole aligned word, 8-bit writes
 * (0aaaaaaa 000000vv) for the bytes around them. Other memory (IOP RAM) cannot be written by codes.
 */
export function rawWrite(space: string, address: number, bytes: Uint8Array): string[] | undefined {
  if (space !== 'ee-ram' && space !== 'ee') { return undefined; }
  const hex8 = (n: number) => (n >>> 0).toString(16).toUpperCase().padStart(8, '0');
  const out: string[] = [];
  for (let i = 0; i < bytes.length;) {
    const at = (address + i) & 0x01ff_ffff;
    if (at % 4 === 0 && i + 4 <= bytes.length) {
      out.push(`${hex8(0x2000_0000 | at)} ${hex8(bytes[i] | (bytes[i + 1] << 8) | (bytes[i + 2] << 16) | (bytes[i + 3] << 24))}`);
      i += 4;
    } else {
      out.push(`${hex8(at)} ${hex8(bytes[i])}`);
      i += 1;
    }
  }
  return out;
}

export const PS2_CHEAT_FORMATS: CheatFormat[] = PS2_FORMATS.map(f => ({
  id: f.id,
  console: 'ps2',
  name: f.name,
  description: f.description,
  raw: f.id === 'ps2.raw',
  write: f.id === 'ps2.raw' ? rawWrite : undefined,
  options: OPTIONS[f.id],
  convert: (text, toId, values) => convertPs2Codes(text, f.id, toId, values as ConvertOptions),
  detect: text => (detectPs2Format(text) === f.id ? 0.8 : 0),
}));
