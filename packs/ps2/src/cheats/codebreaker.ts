// CodeBreaker PS2 code encryption: v1 (versions 1 to 6) and v7 (version 7 and later, keyed by "beefcodes").
// Ported from cb2util's cb2_crypto.c and cheats_common.c (Copyright (C) 2006-2013 Mathias Lafeldt, MIT License:
// see fixtures/README.md), and checked against its test fixtures.
//
// A code list starts raw (unencrypted) or v1-encrypted; a BEEFC0DE (or BEEFC0DF) code switches it to v7, keyed by the
// code's value. Lists usually carry it v1-encrypted: B4336FA9 4DFEFB79 is BEEFC0DE 00000000.

import { CB1_SEEDS, CB7_DEFAULT_KEY, CB7_DEFAULT_SEEDS } from './cbTables';

const u32 = (n: number) => n >>> 0;
const BEEFCODE = 0xbeefc0de;
const isBeefcode = (addr: number) => u32(addr & 0xfffffffe) === BEEFCODE;

// ------------------------------------------------------------------ v1

export function cb1Encrypt(addr: number, val: number): [number, number] {
  const cmd = addr >>> 28;
  const top = u32(addr & 0xff000000);
  let a = u32(((addr & 0xff) << 16) | ((addr >>> 8) & 0xffff));
  a = u32((top | ((a + CB1_SEEDS[1][cmd]) & 0x00ffffff)) ^ CB1_SEEDS[0][cmd]);
  const v = cmd > 2 ? u32(a ^ u32(val + CB1_SEEDS[2][cmd])) : u32(val);
  return [a, v];
}

export function cb1Decrypt(addr: number, val: number): [number, number] {
  const cmd = addr >>> 28;
  const v = cmd > 2 ? u32(u32(addr ^ val) - CB1_SEEDS[2][cmd]) : u32(val);
  const tmp = u32(addr ^ CB1_SEEDS[0][cmd]);
  const a = u32(tmp - CB1_SEEDS[1][cmd]);
  return [u32((tmp & 0xff000000) | ((a & 0xffff) << 8) | ((a >>> 16) & 0xff)), v];
}

// ------------------------------------------------------------------ v7 building blocks

/** ARCFOUR (RC4): a key schedule, then a keystream XORed over the data. */
class Arc4 {
  private readonly perm = new Uint8Array(256);
  private i = 0;
  private j = 0;
  constructor(key: Uint8Array) {
    for (let n = 0; n < 256; n++) { this.perm[n] = n; }
    for (let n = 0, j = 0; n < 256; n++) {
      j = (j + this.perm[n] + key[n % key.length]) & 0xff;
      [this.perm[n], this.perm[j]] = [this.perm[j], this.perm[n]];
    }
  }
  crypt(data: Uint8Array): void {
    for (let n = 0; n < data.length; n++) {
      this.i = (this.i + 1) & 0xff;
      this.j = (this.j + this.perm[this.i]) & 0xff;
      [this.perm[this.i], this.perm[this.j]] = [this.perm[this.j], this.perm[this.i]];
      data[n] ^= this.perm[(this.perm[this.i] + this.perm[this.j]) & 0xff];
    }
  }
}

/** The inverse of an odd x, modulo 2^32 (Newton's method, as cb2util). */
export function modInverse(x: number): number {
  let y = x;
  for (let k = 0; k < 4; k++) { y = Math.imul(y, u32(2 - Math.imul(y, x))); }
  return u32(y);
}

const RSA_MODULUS = 18446744073709551605n; // 0xFFFFFFFFFFFFFFF5
const RSA_DEC_KEY = 11n;
const RSA_ENC_KEY = 2682110966135737091n;

function powMod(base: bigint, exp: bigint, mod: bigint): bigint {
  let result = 1n;
  base %= mod;
  for (; exp > 0n; exp >>= 1n) {
    if (exp & 1n) { result = (result * base) % mod; }
    base = (base * base) % mod;
  }
  return result;
}

/** The code as one 64-bit number raised to the key, when it is below the modulus (else unchanged). */
function rsa(addr: number, val: number, key: bigint): [number, number] {
  const code = (BigInt(addr) << 32n) | BigInt(val);
  if (code >= RSA_MODULUS) { return [addr, val]; }
  const out = powMod(code, key, RSA_MODULUS);
  return [Number(out >> 32n), Number(out & 0xffffffffn)];
}

function wordsToBytes(words: ArrayLike<number>): Uint8Array {
  const out = new Uint8Array(words.length * 4);
  const view = new DataView(out.buffer);
  for (let i = 0; i < words.length; i++) { view.setUint32(i * 4, words[i], true); }
  return out;
}

// ------------------------------------------------------------------ a code list's cipher state

const enum Mode { Raw, V1, V7 }

/** How many lines a code of this command takes (multi-line codes keep their mode). */
function codeLines(addr: number): number {
  const cmd = addr >>> 28;
  if (cmd < 3 || cmd > 6) { return 1; }
  if (cmd === 3) { return addr & 0x00400000 ? 2 : 1; }
  return 2;
}

/** The cipher state across one game's code list (cb2util's globals, reset per game). */
export class CodeBreaker {
  private seeds = new Uint8Array(5 * 256);
  private readonly key = new Uint32Array(5);
  private mode = Mode.Raw;
  private v7Init = false;
  private beefcodf = false;
  private lines = 0;

  private seedWord(table: number, i: number): number {
    const o = table * 256 + i * 4;
    return u32(this.seeds[o] | (this.seeds[o + 1] << 8) | (this.seeds[o + 2] << 16) | (this.seeds[o + 3] << 24));
  }

  private keyBytes(): Uint8Array { return wordsToBytes(this.key); }

  private keyFromSeeds(val: number): void {
    const p = [val & 0xff, (val >>> 8) & 0xff, (val >>> 16) & 0xff, val >>> 24];
    const s = (t: number, i: number) => this.seeds[t * 256 + i];
    this.key[0] = u32((s(3, p[3]) << 24) | (s(2, p[2]) << 16) | (s(1, p[1]) << 8) | s(0, p[0]));
    this.key[1] = u32((s(0, p[3]) << 24) | (s(3, p[2]) << 16) | (s(2, p[1]) << 8) | s(1, p[0]));
    this.key[2] = u32((s(1, p[3]) << 24) | (s(0, p[2]) << 16) | (s(3, p[1]) << 8) | s(2, p[0]));
    this.key[3] = u32((s(2, p[3]) << 24) | (s(1, p[2]) << 16) | (s(0, p[1]) << 8) | s(3, p[0]));
  }

  /** A beefcode's value sets up (init) or changes the key and seeds. */
  private beefcode(init: boolean, val: number): void {
    if (init) {
      this.beefcodf = false;
      this.key.set(CB7_DEFAULT_KEY);
      if (val) { this.seeds = CB7_DEFAULT_SEEDS.slice(); this.keyFromSeeds(val); } else { this.seeds.fill(0); }
    } else if (val) {
      this.keyFromSeeds(val);
    } else {
      this.seeds.fill(0);
      this.key.fill(0, 0, 4);
    }
    // The key encrypts each seed table, and itself for the next.
    for (let i = 0; i < 5; i++) {
      const keyBytes = this.keyBytes();
      const rc4 = new Arc4(keyBytes);
      const table = this.seeds.subarray(i * 256, (i + 1) * 256);
      rc4.crypt(table);
      const next = keyBytes.slice();
      rc4.crypt(next);
      const view = new DataView(next.buffer);
      for (let k = 0; k < 5; k++) { this.key[k] = view.getUint32(k * 4, true); }
    }
  }

  private rc4Code(addr: number, val: number): [number, number] {
    const code = wordsToBytes([addr, val]);
    new Arc4(this.keyBytes()).crypt(code);
    const view = new DataView(code.buffer);
    return [view.getUint32(0, true), view.getUint32(4, true)];
  }

  /** After a BEEFC0DF, the next code's (decrypted) words re-encrypt the seeds. */
  private reseed(addr: number, val: number): void {
    new Arc4(wordsToBytes([addr, val])).crypt(this.seeds);
    this.beefcodf = false;
  }

  private cb7Encrypt(addr: number, val: number): [number, number] {
    const [oldAddr, oldVal] = [addr, val];
    let a = u32(Math.imul(addr, u32(this.key[0] - this.key[1]) | 1));
    let v = u32(Math.imul(val, u32(this.key[2] + this.key[3]) | 1));
    [a, v] = this.rc4Code(a, v);
    [a, v] = rsa(a, v, RSA_ENC_KEY);
    for (let i = 0; i <= 63; i++) {
      a = u32(u32(u32(a + this.seedWord(2, i)) ^ this.seedWord(0, i)) - u32(v ^ this.seedWord(4, i)));
      v = u32(u32(u32(v - this.seedWord(3, i)) ^ this.seedWord(1, i)) + u32(a ^ this.seedWord(4, i)));
    }
    if (isBeefcode(oldAddr)) { this.beefcode(false, oldVal); } else if (this.beefcodf) { this.reseed(oldAddr, oldVal); }
    return [a, v];
  }

  private cb7Decrypt(addr: number, val: number): [number, number] {
    let a = addr;
    let v = val;
    for (let i = 63; i >= 0; i--) {
      v = u32(u32(u32(v - u32(a ^ this.seedWord(4, i))) ^ this.seedWord(1, i)) + this.seedWord(3, i));
      a = u32(u32(u32(a + u32(v ^ this.seedWord(4, i))) ^ this.seedWord(0, i)) - this.seedWord(2, i));
    }
    [a, v] = rsa(a, v, RSA_DEC_KEY);
    [a, v] = this.rc4Code(a, v);
    a = u32(Math.imul(a, modInverse(u32(this.key[0] - this.key[1]) | 1)));
    v = u32(Math.imul(v, modInverse(u32(this.key[2] + this.key[3]) | 1)));
    if (this.beefcodf) { this.reseed(a, v); } else if (isBeefcode(a)) { this.beefcode(false, v); }
    return [a, v];
  }

  /** A beefcode turns v7 on (keyed by its value); BEEFC0DF also reseeds with the next code. */
  private sawBeefcode(addr: number, val: number): void {
    this.beefcode(!this.v7Init, val);
    this.v7Init = true;
    this.mode = Mode.V7;
    this.beefcodf = (addr & 1) === 1;
  }

  /** Encrypts the next code of a list (v1 until a beefcode, v7 after). */
  encrypt(addr: number, val: number): [number, number] {
    const out = this.mode === Mode.V7 ? this.cb7Encrypt(addr, val) : cb1Encrypt(addr, val);
    if (isBeefcode(addr)) { this.sawBeefcode(addr, val); }
    return out;
  }

  /** Decrypts the next code of a list, telling raw from v1 codes as it goes (cb2util's cb_decrypt_code2). */
  decrypt(addr: number, val: number): [number, number] {
    let [a, v] = [u32(addr), u32(val)];
    if (this.mode !== Mode.V7) {
      if (!this.lines) {
        if ((a >>> 24) & 0x0e) {
          if (isBeefcode(a)) { return [a, v]; } // a raw beefcode is left alone
          this.mode = Mode.V1;
          [a, v] = cb1Decrypt(a, v);
        } else {
          this.mode = Mode.Raw;
        }
        this.lines = codeLines(a) - 1;
      } else {
        this.lines--;
        if (this.mode === Mode.Raw) { return [a, v]; }
        [a, v] = cb1Decrypt(a, v);
      }
    } else {
      [a, v] = this.cb7Decrypt(a, v);
      if (!this.lines) {
        this.lines = codeLines(a);
        if (this.lines === 1 && a === 0xffffffff) { this.lines = 0; return [a, v]; }
      }
      this.lines--;
    }
    if (isBeefcode(a)) { this.sawBeefcode(a, v); this.lines = 1; }
    return [a, v];
  }
}

// ------------------------------------------------------------------ code lists as text

const CODE = /^\s*([0-9A-Fa-f]{8})\s+([0-9A-Fa-f]{8})\s*$/;
const TITLE = /^\s*".*"\s*$/;
const hex = (n: number) => n.toString(16).toUpperCase().padStart(8, '0');

/**
 * Decrypts a code list (raw, v1 or v7, mixed), keeping titles and descriptions. Each "Game title" line starts
 * afresh; beefcodes and the lines that only key the cipher are left out, as cb2util prints them.
 */
export function decryptCodeList(text: string): string {
  let cb = new CodeBreaker();
  let beefcodf = false;
  let fixBeef = 0;
  const out: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    if (TITLE.test(line)) { cb = new CodeBreaker(); beefcodf = false; fixBeef = 0; out.push(line); continue; }
    const m = CODE.exec(line);
    if (!m) { out.push(line); continue; }
    const [a, v] = cb.decrypt(parseInt(m[1], 16), parseInt(m[2], 16));
    if (beefcodf) { beefcodf = false; continue; }
    if (fixBeef) {
      if (a === 0x000ffffe || a === 0x000fffff) { fixBeef--; continue; }
      fixBeef = 0;
    }
    if (isBeefcode(a)) { beefcodf = (a & 1) === 1; fixBeef = 2; continue; }
    beefcodf = false;
    out.push(`${hex(a)} ${hex(v)}`);
  }
  return out.join('\n');
}

/**
 * Encrypts a raw code list. v7 puts the common key (BEEFC0DE 00000000, written B4336FA9 4DFEFB79) before each
 * game's first code; v1 encrypts each code alone. Beefcodes already in the list are kept and take effect.
 */
export function encryptCodeList(text: string, version: 'v1' | 'v7'): string {
  let cb = new CodeBreaker();
  let keyed = false;
  const out: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    if (TITLE.test(line)) { cb = new CodeBreaker(); keyed = false; out.push(line); continue; }
    const m = CODE.exec(line);
    if (!m) { out.push(line); continue; }
    const [a, v] = [parseInt(m[1], 16), parseInt(m[2], 16)];
    if (version === 'v7' && !keyed && !isBeefcode(a)) {
      const [ka, kv] = cb.encrypt(BEEFCODE, 0);
      out.push(`${hex(ka)} ${hex(kv)}`);
    }
    keyed = true;
    const [ea, ev] = cb.encrypt(a, v);
    out.push(`${hex(ea)} ${hex(ev)}`);
  }
  return out.join('\n');
}

/** How a list looks: v7 (has a beefcode), v1 (encrypted command bytes) or raw. */
export function detectCodeBreaker(text: string): 'v7' | 'v1' | 'raw' | undefined {
  const codes = text.split(/\r?\n/).map(l => CODE.exec(l)).filter((m): m is RegExpExecArray => !!m)
    .map(m => [parseInt(m[1], 16), parseInt(m[2], 16)] as const);
  if (!codes.length) { return undefined; }
  if (codes.some(([a, v]) => isBeefcode(a) || isBeefcode(cb1Decrypt(a, v)[0]))) { return 'v7'; }
  return codes.some(([a]) => (a >>> 24) & 0x0e) ? 'v1' : 'raw';
}
