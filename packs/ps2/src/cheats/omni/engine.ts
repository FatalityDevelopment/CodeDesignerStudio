// Converting PS2 code lists between devices and encryptions, as omniconvert does: every cheat (a description and
// its codes) is decrypted from the input format (state such as the Action Replay seed or CodeBreaker's key carries
// on to the next cheat), translated from the input device's code types to the output device's, then encrypted.
// Titles in quotes ("Game") start a new game: CodeBreaker's key starts afresh there, as in cb2util.

import { CodeBreaker } from '../codebreaker';
import { AR1_SEED, Ar2Seed, ar1BatchDecrypt, ar1BatchEncrypt, ar2AddKeyCode, ar2BatchDecrypt, ar2BatchEncrypt } from './ar2';
import { ARMAX_CODE, armaxDecryptFull, armaxEncryptFull, armaxFromText, armaxMakeVerifier, armaxToText, armaxVerifierLines } from './armax';
import { Gs3, gs3AddVerifier } from './gs3';
import { Device, translate, translateError } from './translate';

export { Device };

export const enum Crypt { AR1, AR2, ARMAX, CB, CB7_COMMON, GS3, GS5, MAXRAW, RAW, CB7_KEYED }

export interface Ps2Format { id: string; name: string; device: Device; crypt: Crypt; description: string }

/** The formats, as omniconvert lists them (with cb2util's keyed CodeBreaker v7 added). */
export const PS2_FORMATS: readonly Ps2Format[] = [
  { id: 'ps2.raw', name: 'Raw (unencrypted)', device: Device.STD, crypt: Crypt.RAW, description: 'Address and value as the game sees them: 2096F5B8 000000BE.' },
  { id: 'ps2.ar-raw', name: 'Raw for Action Replay / GameShark v1-v2', device: Device.AR2, crypt: Crypt.RAW, description: 'Unencrypted, with Action Replay\'s code types.' },
  { id: 'ps2.cb-raw', name: 'Raw for CodeBreaker / Xploder v1-v3', device: Device.CB, crypt: Crypt.RAW, description: 'Unencrypted, with CodeBreaker\'s code types.' },
  { id: 'ps2.gs3-raw', name: 'Raw for GameShark v3+ / Xploder v4+', device: Device.GS3, crypt: Crypt.RAW, description: 'Unencrypted, with GameShark 3\'s code types.' },
  { id: 'ps2.maxraw', name: 'Raw for Action Replay MAX', device: Device.ARMAX, crypt: Crypt.MAXRAW, description: 'Unencrypted AR MAX code types, as hex.' },
  { id: 'ps2.ar1', name: 'Action Replay v1 / Interact GameShark v1 / Swap Magic Coder', device: Device.AR1, crypt: Crypt.AR1, description: 'Encrypted with the fixed v1 seed.' },
  { id: 'ps2.ar2', name: 'Action Replay v2 / Interact GameShark v2', device: Device.AR2, crypt: Crypt.AR2, description: 'Keyed by a DEADFACE code; enable codes get one first.' },
  { id: 'ps2.armax', name: 'Action Replay MAX', device: Device.ARMAX, crypt: Crypt.ARMAX, description: 'XXXX-XXXX-XXXXX codes; each cheat starts with a verifier line (game id, region).' },
  { id: 'ps2.cb', name: 'CodeBreaker v1+ / Xploder v1-v3', device: Device.CB, crypt: Crypt.CB, description: 'v1 encryption, and v7 after a BEEFC0DE code. Reads raw, v1 and v7 codes.' },
  { id: 'ps2.cb7', name: 'CodeBreaker v7+ (with key line)', device: Device.CB, crypt: Crypt.CB7_KEYED, description: 'Each game starts with the common key B4336FA9 4DFEFB79 (BEEFC0DE 00000000).' },
  { id: 'ps2.cb7-common', name: 'CodeBreaker v7 Common (no key line)', device: Device.CB, crypt: Crypt.CB7_COMMON, description: 'v7 with the common key assumed, as CMGSCCC.com lists codes.' },
  { id: 'ps2.gs3', name: 'GameShark v3-v4 / Xploder v4', device: Device.GS3, crypt: Crypt.GS3, description: 'Each code carries its key (1-4).' },
  { id: 'ps2.gs5', name: 'GameShark v5+ / Xploder v5 (with verifier)', device: Device.GS3, crypt: Crypt.GS5, description: 'As v3, with a 76 verifier line holding the codes\' CRC.' },
];

export interface ConvertOptions {
  /** AR MAX output: the game id (13 bits) and region (0 USA, 1 PAL, 2 Japan) for new verifiers. */
  armaxGameId?: number;
  armaxRegion?: number;
  /** "Raw for Action Replay MAX" input: whether each cheat starts with its verifier (omniconvert's manual mode). */
  maxRawHasVerifier?: boolean;
  /** GameShark output key, 1-4 (4 by default). */
  gs3Key?: number;
  /** Action Replay v2 output seed, for the DEADFACE code (AR1's seed by default). */
  ar2Seed?: number;
  /** Random numbers 0-32767, for AR MAX code ids (Math.random by default). */
  random?: () => number;
}

interface Cheat { text: string[]; code: number[]; error: number; title?: boolean }

const HEX_PAIR = /^\s*([0-9A-Fa-f]{8})\s*([0-9A-Fa-f]{8})\s*$/;

/** Splits a list into cheats: description lines, then code lines. Blank lines and titles are kept as text. */
function parse(text: string): Cheat[] {
  const cheats: Cheat[] = [];
  let current: Cheat | undefined;
  for (const line of text.split(/\r?\n/)) {
    const hex = HEX_PAIR.exec(line);
    const max = ARMAX_CODE.test(line.trim()) ? armaxFromText(line.trim()).words : undefined;
    if (hex || max) {
      if (!current) { current = { text: [], code: [], error: 0 }; cheats.push(current); }
      current.code.push(...(hex ? [parseInt(hex[1], 16), parseInt(hex[2], 16)] : max!));
      continue;
    }
    const title = /^\s*".*"\s*$/.test(line);
    if (!line.trim() || title || (current && current.code.length)) {
      if (!line.trim() || title) {
        cheats.push({ text: [line], code: [], error: 0, title });
        current = undefined;
        continue;
      }
      current = undefined;
    }
    if (!current) { current = { text: [], code: [], error: 0 }; cheats.push(current); }
    current.text.push(line);
  }
  return cheats;
}

/** Converts a code list from one format to another; descriptions, titles and blank lines are kept. */
export function convertPs2Codes(text: string, fromId: string, toId: string, options: ConvertOptions = {}): string {
  const from = PS2_FORMATS.find(f => f.id === fromId);
  const to = PS2_FORMATS.find(f => f.id === toId);
  if (!from || !to) { throw new Error(`Unknown format ${from ? toId : fromId}.`); }
  const random = options.random ?? (() => Math.floor(Math.random() * 0x8000));
  const cheats = parse(text);
  const ar2 = new Ar2Seed(options.ar2Seed ?? AR1_SEED);
  let gameId = options.armaxGameId ?? 0x1b00;
  let region = options.armaxRegion ?? 0;

  // Decrypt and translate every cheat. (GameShark's seed tables and line state carry over, as in omniconvert.)
  const gs3 = new Gs3();
  let cb = new CodeBreaker();
  if (from.crypt === Crypt.CB7_COMMON) { cb.setCommonV7(); }
  let beefcodf = false;
  let fixBeef = 0;
  for (const cheat of cheats) {
    if (cheat.title) {
      cb = new CodeBreaker();
      if (from.crypt === Crypt.CB7_COMMON) { cb.setCommonV7(); }
      beefcodf = false; fixBeef = 0;
    }
    if (!cheat.code.length) { continue; }
    const code = cheat.code;
    switch (from.crypt) {
      case Crypt.AR1: ar1BatchDecrypt(code); break;
      case Crypt.AR2: ar2BatchDecrypt(code, ar2); break;
      case Crypt.ARMAX: {
        const ids = armaxDecryptFull(code, ar2);
        if (ids) { gameId = ids.gameId; region = ids.region; } else { cheat.error = 0xff; }
        break;
      }
      case Crypt.CB: case Crypt.CB7_COMMON: case Crypt.CB7_KEYED: {
        const out: number[] = [];
        for (let i = 0; i + 1 < code.length; i += 2) {
          const [a, v] = cb.decrypt(code[i], code[i + 1]);
          // Beefcodes, and the lines that only key the cipher, are left out (as cb2util and omniconvert do).
          if (beefcodf) { beefcodf = false; continue; }
          if (fixBeef) {
            if (a === 0x000ffffe || a === 0x000fffff) { fixBeef--; continue; }
            fixBeef = 0;
          }
          if ((a & 0xfffffffe) >>> 0 === 0xbeefc0de) { beefcodf = (a & 1) === 1; fixBeef = 2; continue; }
          out.push(a, v);
        }
        code.splice(0, code.length, ...out);
        break;
      }
      case Crypt.GS3: case Crypt.GS5: gs3.batchDecrypt(code); break;
      default: break;
    }
    if (!code.length) { continue; }
    if (from.device === Device.ARMAX && to.device !== Device.ARMAX && (from.crypt === Crypt.ARMAX || options.maxRawHasVerifier)) {
      const lines = armaxVerifierLines(code);
      code.splice(0, Math.max(0, lines) * 2);
    }
    let error = 0;
    if (code.length > 1) {
      const t = translate(code, from.device, to.device);
      code.splice(0, code.length, ...t.code);
      error = t.error;
    }
    // AR MAX output needs a verifier: new for other devices' codes, and for AR MAX raw input that has none.
    if (!error && to.device === Device.ARMAX) {
      const fromOther = from.device !== Device.ARMAX && code.length > 1;
      const rawWithout = from.device === Device.ARMAX && from.crypt !== Crypt.ARMAX && !options.maxRawHasVerifier;
      if (fromOther || rawWithout) { code.unshift(...armaxMakeVerifier(code, gameId, region, random)); }
    }
    if (!cheat.error) { cheat.error = error; }
  }

  // Encrypt them.
  let cbOut = new CodeBreaker();
  if (to.crypt === Crypt.CB7_COMMON) { cbOut.setCommonV7(); }
  let gameStarted = false;
  const out: string[] = [];
  for (const cheat of cheats) {
    if (cheat.title) {
      cbOut = new CodeBreaker();
      if (to.crypt === Crypt.CB7_COMMON) { cbOut.setCommonV7(); }
      gameStarted = false;
    }
    const code = cheat.code;
    // Failed cheats are encrypted too (their codes so far), as omniconvert does.
    if (code.length) {
      switch (to.crypt) {
        case Crypt.AR1: ar1BatchEncrypt(code); break;
        case Crypt.AR2: ar2AddKeyCode(code, ar2); ar2BatchEncrypt(code, ar2); break;
        case Crypt.ARMAX: if (!armaxEncryptFull(code, ar2) && !cheat.error) { cheat.error = 0xff; } break;
        case Crypt.CB: case Crypt.CB7_COMMON: case Crypt.CB7_KEYED: {
          const enc: number[] = [];
          if (to.crypt === Crypt.CB7_KEYED && !gameStarted && (code[0] & 0xfffffffe) >>> 0 !== 0xbeefc0de) {
            enc.push(...cbOut.encrypt(0xbeefc0de, 0));
          }
          for (let i = 0; i + 1 < code.length; i += 2) { enc.push(...cbOut.encrypt(code[i], code[i + 1])); }
          code.splice(0, code.length, ...enc);
          break;
        }
        case Crypt.GS3: gs3.batchEncrypt(code, options.gs3Key ?? 4); break;
        case Crypt.GS5: gs3.batchEncrypt(code, options.gs3Key ?? 4); gs3AddVerifier(code); break;
        default: break;
      }
      gameStarted = true;
    }
    out.push(...cheat.text);
    for (let i = 0; i + 1 < code.length; i += 2) {
      out.push(to.crypt === Crypt.ARMAX
        ? armaxToText(code[i], code[i + 1])
        : `${code[i].toString(16).toUpperCase().padStart(8, '0')} ${code[i + 1].toString(16).toUpperCase().padStart(8, '0')}`);
    }
    if (cheat.error) { out.push(`// ${translateError(cheat.error)}`); }
  }
  return out.join('\n');
}

const hexPairs = (text: string) => text.split(/\r?\n/).map(l => HEX_PAIR.exec(l)).filter((m): m is RegExpExecArray => !!m)
  .map(m => [parseInt(m[1], 16), parseInt(m[2], 16)] as const);

/**
 * How much a list looks like plain codes: the share of lines whose address word leaves bits 25-27 clear (PS2
 * addresses fit in 25 bits). Second lines of long codes count against it a little; encrypted words pass 1 in 8.
 */
function plainness(text: string): number {
  const codes = hexPairs(text);
  return codes.length ? codes.filter(([a]) => ((a >>> 25) & 7) === 0).length / codes.length : 0;
}

/** The format a list is most likely in: by its markers, else by which decryption gives the plainest codes. */
export function detectPs2Format(text: string): string | undefined {
  const lines = text.split(/\r?\n/).map(l => l.trim()).filter(l => l && !/^".*"$/.test(l));
  const max = lines.filter(l => ARMAX_CODE.test(l)).length;
  const hex = hexPairs(text);
  if (max && !hex.length) { return 'ps2.armax'; }
  if (!hex.length) { return undefined; }
  const isBeef = (a: number) => (a & 0xfffffffe) >>> 0 === 0xbeefc0de;
  if (hex.some(([a, v]) => isBeef(a) || isBeef(new CodeBreaker().decrypt(a, v)[0]))) { return 'ps2.cb'; }
  if (hex.some(([a, v]) => a === 0xdeadface || new Ar2Seed(AR1_SEED).decrypt(a, v)[0] === 0xdeadface)) { return 'ps2.ar2'; }
  if (hex.some(([a]) => a >>> 24 === 0x76 || a >>> 24 === 0x77)) { return 'ps2.gs5'; }
  const raw = plainness(text);
  if (raw >= 0.75) { return 'ps2.raw'; }
  let best = { id: 'ps2.raw', score: raw };
  for (const [id, device] of [['ps2.cb', 'ps2.cb-raw'], ['ps2.cb7-common', 'ps2.cb-raw'], ['ps2.ar1', 'ps2.ar-raw'], ['ps2.gs3', 'ps2.gs3-raw']] as const) {
    let score = 0;
    try { score = plainness(convertPs2Codes(text, id, device)); } catch { score = 0; }
    if (score > best.score) { best = { id, score }; }
  }
  return best.id;
}
