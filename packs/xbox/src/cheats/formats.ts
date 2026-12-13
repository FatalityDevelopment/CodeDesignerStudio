// The Xbox's cheat code format for Convert Cheat Codes, the Cheat Manager and Memory Diff: raw codes in CodeBreaker's
// layout on the CPU's linear addresses (`TAAAAAAA VVVVVVVV`), as XboxEmulator's cheat engine runs them (`xbox-raw`):
// 0/1/2 write 8/16/32 bits, 3 increments, 4 slides, 5 copies, 6 pointer writes, 7 bitwise, C every Nth frame, D/E
// conditions.

import type { CheatFormat } from '../../../../web/src/platform/cheats';

const LINE = /^\s*([0-9A-Fa-f]{8})[\s:]+([0-9A-Fa-f]{8})\s*$/;
const hex8 = (n: number) => (n >>> 0).toString(16).toUpperCase().padStart(8, '0');
/** The code types the engine runs (the first digit). */
const TYPES = new Set('01234567CDE');

/** Codes that write `bytes` at linear `address` (the `x86` space); undefined elsewhere or past 28 bits. */
export function rawWrite(space: string, address: number, bytes: Uint8Array): string[] | undefined {
  if (space !== 'x86' || address < 0 || address + bytes.length > 0x1000_0000) { return undefined; }
  const out: string[] = [];
  for (let i = 0; i < bytes.length;) {
    const at = address + i;
    if (at % 4 === 0 && i + 4 <= bytes.length) {
      out.push(`${hex8(0x2000_0000 | at)} ${hex8(bytes[i] | bytes[i + 1] << 8 | bytes[i + 2] << 16 | bytes[i + 3] << 24)}`);
      i += 4;
    } else if (at % 2 === 0 && i + 2 <= bytes.length) {
      out.push(`${hex8(0x1000_0000 | at)} ${hex8(bytes[i] | bytes[i + 1] << 8)}`);
      i += 2;
    } else {
      out.push(`${hex8(at)} ${hex8(bytes[i])}`);
      i += 1;
    }
  }
  return out;
}

/** How much `text` looks like raw Xbox codes: the share of its code lines whose type the engine runs. */
export function detectRaw(text: string): number {
  const codes = text.split(/\r?\n/).map(l => LINE.exec(l)).filter((m): m is RegExpExecArray => m !== null);
  if (!codes.length) { return 0; }
  const known = codes.filter(m => TYPES.has(m[1][0].toUpperCase())).length;
  return known / codes.length;
}

export const XBOX_CHEAT_FORMATS: CheatFormat[] = [{
  id: 'xbox.raw',
  console: 'xbox',
  name: 'Raw',
  description: 'CodeBreaker\'s raw layout on the CPU\'s linear addresses: 0/1/2 write 8/16/32 bits, 3 increment, '
    + '4 slide, 5 copy, 6 pointer write, 7 bitwise, C every Nth frame, D and E conditions. Code Designer\'s patches '
    + 'compile to it.',
  raw: true,
  write: rawWrite,
  convert: text => text,
  detect: detectRaw,
}];
