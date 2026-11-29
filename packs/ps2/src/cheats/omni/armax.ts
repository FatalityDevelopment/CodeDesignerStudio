// Action Replay MAX: codes written as 13 letters and digits (XXXX-XXXX-XXXXX), a DES-like block cipher over each
// line, a verifier (the first line or lines: game id, code id, region, a checksum nibble), and AR2 encryption
// (key 04030209) inside, after the verifier. Ported from omniconvert's armax.c (Parasyte, Pyriel; GPL-2.0-or-later).

import { Ar2Seed, ar2BatchDecrypt, ar2BatchEncrypt } from './ar2';
import {
  CRC_TABLE0, CRC_TABLE1, GEN_SUB_TABLE, GEN_TABLE0, GEN_TABLE1, GEN_TABLE2, GEN_TABLE3, TABLE0, TABLE1, TABLE2, TABLE3,
  TABLE4, TABLE5, TABLE6, TABLE7,
} from './armaxTables';

const u32 = (n: number) => n >>> 0;
export const ARMAX_AR2_KEY = 0x04030209;
const ALPHABET = '0123456789ABCDEFGHJKMNPQRTUVWXYZ';

const rotl = (v: number, r: number) => u32((v << r) | (v >>> (32 - r)));
const rotr = (v: number, r: number) => u32((v >>> r) | (v << (32 - r)));
export const byteswap = (v: number) => u32((v << 24) | ((v << 8) & 0x00ff0000) | ((v >>> 8) & 0x0000ff00) | (v >>> 24));

/** The 32 round keys. */
const SEEDS: readonly number[] = (() => {
  const seeds = new Array<number>(32).fill(0);
  const array0 = GEN_TABLE0.map(g => ((GEN_SUB_TABLE[(g - 1) >> 3] & GEN_TABLE1[(g - 1) & 7]) ? 1 : 0));
  for (let i = 0; i < 16; i++) {
    const array1 = new Array<number>(0x38);
    const array2 = new Array<number>(8).fill(0);
    for (let j = 0; j < 0x38; j++) {
      let t = (GEN_TABLE2[i] + j) & 0xff;
      if (j > 0x1b) { if (t > 0x37) { t -= 0x1c; } } else if (t > 0x1b) { t -= 0x1c; }
      array1[j] = array0[t];
    }
    for (let j = 0; j < 0x30; j++) {
      if (!array1[GEN_TABLE3[j] - 1]) { continue; }
      const t = Math.floor(j / 6);
      array2[t] |= GEN_TABLE1[j - t * 6] >> 2;
    }
    seeds[i << 1] = u32((array2[0] << 24) | (array2[2] << 16) | (array2[4] << 8) | array2[6]);
    seeds[(i << 1) + 1] = u32((array2[1] << 24) | (array2[3] << 16) | (array2[5] << 8) | array2[7]);
  }
  for (let i = 0, j = 0x1f; i < 16; i += 2, j -= 2) {
    [seeds[i], seeds[j - 1]] = [seeds[j - 1], seeds[i]];
    [seeds[i + 1], seeds[j]] = [seeds[j], seeds[i + 1]];
  }
  return seeds;
})();

function round(x: number, s1: number, s2: number): number {
  const t = rotr(x, 4) ^ s1;
  const t2 = x ^ s2;
  return u32(TABLE6[t & 0x3f] ^ TABLE4[(t >>> 8) & 0x3f] ^ TABLE2[(t >>> 16) & 0x3f] ^ TABLE0[(t >>> 24) & 0x3f]
    ^ TABLE7[t2 & 0x3f] ^ TABLE5[(t2 >>> 8) & 0x3f] ^ TABLE3[(t2 >>> 16) & 0x3f] ^ TABLE1[(t2 >>> 24) & 0x3f]);
}

function unscramble1(a: number, v: number): [number, number] {
  let t: number;
  v = rotl(v, 4);
  t = (a ^ v) & 0xf0f0f0f0; a ^= t; v = rotr(u32(v ^ t), 0x14);
  t = (a ^ v) & 0xffff0000; a ^= t; v = rotr(u32(v ^ t), 0x12);
  t = (a ^ v) & 0x33333333; a ^= t; v = rotr(u32(v ^ t), 6);
  t = (a ^ v) & 0x00ff00ff; a ^= t; v = rotl(u32(v ^ t), 9);
  t = (a ^ v) & 0xaaaaaaaa; a = rotl(u32(a ^ t), 1); v ^= t;
  return [u32(a), u32(v)];
}

function unscramble2(a: number, v: number): [number, number] {
  let t: number;
  v = rotr(v, 1);
  t = (a ^ v) & 0xaaaaaaaa; v ^= t; a = rotr(u32(a ^ t), 9);
  t = (a ^ v) & 0x00ff00ff; v ^= t; a = rotl(u32(a ^ t), 6);
  t = (a ^ v) & 0x33333333; v ^= t; a = rotl(u32(a ^ t), 0x12);
  t = (a ^ v) & 0xffff0000; v ^= t; a = rotl(u32(a ^ t), 0x14);
  t = (a ^ v) & 0xf0f0f0f0; v ^= t; a = rotr(u32(a ^ t), 4);
  return [u32(a), u32(v)];
}

function scramble1(a: number, v: number): [number, number] {
  let t: number;
  a = rotl(a, 4);
  t = (a ^ v) & 0xf0f0f0f0; v ^= t; a = rotr(u32(a ^ t), 0x14);
  t = (a ^ v) & 0xffff0000; v ^= t; a = rotr(u32(a ^ t), 0x12);
  t = (a ^ v) & 0x33333333; v ^= t; a = rotr(u32(a ^ t), 6);
  t = (a ^ v) & 0x00ff00ff; v ^= t; a = rotl(u32(a ^ t), 9);
  t = (a ^ v) & 0xaaaaaaaa; v = rotl(u32(v ^ t), 1); a ^= t;
  return [u32(a), u32(v)];
}

function scramble2(a: number, v: number): [number, number] {
  let t: number;
  a = rotr(a, 1);
  t = (a ^ v) & 0xaaaaaaaa; a ^= t; v = rotr(u32(v ^ t), 9);
  t = (a ^ v) & 0x00ff00ff; a ^= t; v = rotl(u32(v ^ t), 6);
  t = (a ^ v) & 0x33333333; a ^= t; v = rotl(u32(v ^ t), 0x12);
  t = (a ^ v) & 0xffff0000; a ^= t; v = rotl(u32(v ^ t), 0x14);
  t = (a ^ v) & 0xf0f0f0f0; a ^= t; v = rotr(u32(v ^ t), 4);
  return [u32(a), u32(v)];
}

function decryptLine(code: number[], i: number): void {
  let [a, v] = unscramble1(byteswap(code[i]), byteswap(code[i + 1]));
  for (let k = 0; k < 32;) {
    a = u32(a ^ round(v, SEEDS[k], SEEDS[k + 1])); k += 2;
    v = u32(v ^ round(a, SEEDS[k], SEEDS[k + 1])); k += 2;
  }
  [a, v] = unscramble2(a, v);
  code[i] = byteswap(v);
  code[i + 1] = byteswap(a);
}

function encryptLine(code: number[], i: number): void {
  let v = byteswap(code[i]);
  let a = byteswap(code[i + 1]);
  [a, v] = scramble1(a, v);
  for (let k = 31; k >= 0;) {
    v = u32(v ^ round(a, SEEDS[k - 1], SEEDS[k])); k -= 2;
    a = u32(a ^ round(v, SEEDS[k - 1], SEEDS[k])); k -= 2;
  }
  [a, v] = scramble2(a, v);
  code[i] = byteswap(a);
  code[i + 1] = byteswap(v);
}

function crc16(code: number[]): number {
  let ret = 0;
  for (let w = 0; w < code.length && w < 0x100; w++) {
    for (let i = 0; i < 4; i++) {
      const b = ((code[w] >>> (i << 3)) ^ ret) & 0xff;
      ret = (CRC_TABLE0[(b >> 4) & 0x0f] ^ CRC_TABLE1[b & 0x0f] ^ (ret >> 8)) & 0xffff;
    }
  }
  return ret;
}

function checkNibble(code: number[]): number {
  const t = crc16(code);
  return ((t >> 12) ^ (t >> 8) ^ (t >> 4) ^ t) & 0x0f;
}

/** Reads bits from the code words, most significant first (getbitstring). */
class BitReader {
  constructor(private readonly code: number[], private word: number, private bit: number) {}
  read(len: number): number | undefined {
    let out = 0;
    while (len--) {
      if (this.bit > 0x1f) { this.bit = 0; this.word++; }
      if (this.word >= this.code.length) { return undefined; }
      out = u32((out << 1) | ((this.code[this.word] >>> (0x1f - this.bit)) & 1));
      this.bit++;
    }
    return out;
  }
}

/** What the verifier says, once decrypted. */
export interface ArmaxIds { gameId: number; region: number }

/** Decrypts every line; false when the checksum does not match (batchdecrypt). */
export function armaxBatchDecrypt(code: number[]): { ok: boolean; ids: ArmaxIds } {
  for (let i = 0; i + 1 < code.length; i += 2) { decryptLine(code, i); }
  const bits = new BitReader(code, 0, 4);
  const gameId = bits.read(13) ?? 0;
  bits.read(19); bits.read(1); bits.read(1);
  const region = bits.read(2) ?? 0;
  const check = code[0] >>> 28;
  code[0] = u32(code[0] & 0x0fffffff);
  return { ok: check === checkNibble(code), ids: { gameId, region } };
}

/** Puts the checksum in and encrypts every line; false when the first word's top nibble is not free. */
export function armaxBatchEncrypt(code: number[]): boolean {
  if (code[0] >>> 28) { return false; }
  code[0] = u32(code[0] | (checkNibble(code) << 28));
  for (let i = 0; i + 1 < code.length; i += 2) { encryptLine(code, i); }
  return true;
}

const EXPANSION_SIZES = [6, 10, 12, 19, 19, 8, 7, 32];

/** How many lines the verifier takes, from its bit string (armReadVerifier); -1 when it runs past the code. */
export function armaxVerifierLines(code: number[]): number {
  const bits = new BitReader(code, 1, 8);
  let term = bits.read(1);
  if (term === undefined) { return -1; }
  let count = 1;
  while (!term) {
    const sizeIndex = bits.read(3);
    if (sizeIndex === undefined) { return -1; }
    count += 3;
    if (bits.read(EXPANSION_SIZES[sizeIndex]) === undefined) { return -1; }
    term = bits.read(1);
    if (term === undefined) { return -1; }
    count += EXPANSION_SIZES[sizeIndex] + 1;
  }
  count -= 24;
  let lines = 1;
  while (count > 0) { lines++; count -= 64; }
  return lines;
}

/** Decrypts an AR MAX cheat: lines, then the AR2 layer after the verifier. Returns the verifier's ids, or undefined. */
export function armaxDecryptFull(code: number[], seed: Ar2Seed): ArmaxIds | undefined {
  const { ok, ids } = armaxBatchDecrypt(code);
  if (!ok) { return undefined; }
  const lines = armaxVerifierLines(code);
  if (lines === -1) { return undefined; }
  const start = lines << 1;
  if (code.length > start) {
    const body = code.slice(start).map(byteswap);
    seed.set(ARMAX_AR2_KEY);
    ar2BatchDecrypt(body, seed);
    code.splice(start, code.length - start, ...body);
  }
  return ids;
}

/** Encrypts an AR MAX cheat (its verifier first): the AR2 layer after the verifier, then every line. */
export function armaxEncryptFull(code: number[], seed: Ar2Seed): boolean {
  const lines = armaxVerifierLines(code);
  if (lines === -1) { return false; }
  const start = lines << 1;
  if (code.length > start) {
    const body = code.slice(start);
    seed.set(ARMAX_AR2_KEY);
    ar2BatchEncrypt(body, seed);
    code.splice(start, code.length - start, ...body.map(byteswap));
  }
  return armaxBatchEncrypt(code);
}

/** A new verifier line: game id, a random code id, region, and whether it is a master (enable) code. */
export function armaxMakeVerifier(code: number[], gameId: number, region: number, random: () => number): [number, number] {
  let master = 0;
  for (let j = 0; j < code.length; j += 2) { if (code[j] >>> 25 === 0x62) { master = 1; } }
  const v0 = u32((gameId << 15) | (random() % 0x8000));
  const v1 = u32(((random() % 0x10) << 28) | 0x00800000 | (master << 27) | (region << 24));
  return [v0, v1];
}

// ------------------------------------------------------------------ text

export const ARMAX_CODE = /^[0-9A-HJKMNPQRT-Z]{4}-[0-9A-HJKMNPQRT-Z]{4}-[0-9A-HJKMNPQRT-Z]{5}$/i;

const parity64 = (w0: number, w1: number) => {
  let p = 0;
  for (let x = w0; x; x &= x - 1) { p ^= 1; }
  for (let x = w1; x; x &= x - 1) { p ^= 1; }
  return p;
};

/** XXXX-XXXX-XXXXX as two words, and whether its parity character agrees (alphatobin). */
export function armaxFromText(text: string): { words: [number, number]; parityOk: boolean } {
  const c = text.toUpperCase().replace(/-/g, '').split('').map(ch => ALPHABET.indexOf(ch));
  let w0 = 0;
  for (let i = 0; i < 6; i++) { w0 |= c[i] << ((5 - i) * 5 + 2); }
  w0 = u32(w0 | (c[6] >> 3));
  let w1 = 0;
  for (let i = 0; i < 6; i++) { w1 |= c[i + 6] << ((5 - i) * 5 + 4); }
  w1 = u32(w1 | (c[12] >> 1));
  return { words: [w0, w1], parityOk: parity64(w0, w1) === (c[12] & 1) };
}

/** Two words as XXXX-XXXX-XXXXX (bintoalpha). */
export function armaxToText(w0: number, w1: number): string {
  const c: number[] = [];
  for (let i = 0; i < 6; i++) { c.push((w0 >>> ((5 - i) * 5 + 2)) & 0x1f); }
  c.push(((w0 << 3) | (w1 >>> 29)) & 0x1f);
  for (let i = 1; i < 6; i++) { c.push((w1 >>> ((5 - i) * 5 + 4)) & 0x1f); }
  c.push(((w1 << 1) & 0x1e) | parity64(w0, w1));
  const s = c.map(n => ALPHABET[n]).join('');
  return `${s.slice(0, 4)}-${s.slice(4, 8)}-${s.slice(8)}`;
}
