// GameShark v3+ / Xploder v4+ encryption: each code carries its key (1-4, bits 25-27 of the address); keys shuffle
// bits or bytes through seed tables built with an adapted Mersenne Twister, and two-line code types encrypt their
// second line with a second scheme. Key 7 codes reseed. GameShark v5 adds a "76" verifier line holding a CRC.
// Ported from omniconvert's gs3.c (Pyriel; GPL-2.0-or-later).

const u32 = (n: number) => n >>> 0;
const STATE_SIZE = 624;
const SMASK = 0x80000000;
const LMASK = 0x7fffffff;
const DECISION = [0, 0x9908b0df];
const HSEEDS = [0x6c27, 0x1d38, 0x7fe1];
const DECRYPT_MASK = 0xf1ffffff;
/** Table sizes, by table: X1 (second lines of keys 1-2), key 2, key 1, keys 3-4 and their second lines. */
const SIZES = [0x40, 0x39, 0x19, 0x100];
const X1 = 0;
const K2 = 1;
const K1 = 2;
const K34 = 3;

const getByte = (w: number, n: number) => (w >>> ((n - 1) << 3)) & 0xff;
const bytesToWord = (a: number, b: number, c: number, d: number) => u32((a << 24) | (b << 16) | (c << 8) | d);

/** The CCITT 16-bit CRC table (GameShark v5 verifiers). */
const CCITT = (() => {
  const t = new Uint16Array(256);
  for (let i = 0; i < 256; i++) {
    let v = i << 8;
    for (let j = 0; j < 8; j++) { v = v & 0x8000 ? ((v << 1) ^ 0x1021) & 0xffff : (v << 1) & 0xffff; }
    t[i] = v;
  }
  return t;
})();

/** The CRC of code words as the outside world writes them (big-endian). */
export function gs3Crc(code: number[]): number {
  let crc = 0;
  for (const w of code) {
    for (const b of [w >>> 24, (w >>> 16) & 0xff, (w >>> 8) & 0xff, w & 0xff]) {
      crc = ((crc << 8) ^ CCITT[((crc >> 8) ^ b) & 0xff]) & 0xffff;
    }
  }
  return crc;
}

/** The encryption state: seed tables (rebuilt by key-7 codes) and whether the next line is a second line. */
export class Gs3 {
  private readonly mt = new Uint32Array(STATE_SIZE);
  private passcount = STATE_SIZE;
  private readonly enc = SIZES.map(s => new Uint8Array(Math.max(s, 0x100)));
  private readonly dec = SIZES.map(s => new Uint8Array(Math.max(s, 0x100)));
  private lineTwo = false;
  private xkey = 0;

  constructor() { this.buildSeeds(HSEEDS[0], HSEEDS[1], HSEEDS[2]); }

  private initMt(seed: number): void {
    let w = u32(seed);
    for (let i = 0; i < STATE_SIZE; i++) {
      const ms = w & 0xffff0000;
      w = u32(Math.imul(w, 69069) + 1);
      const ls = w & 0xffff0000;
      this.mt[i] = u32((ls >>> 16) | ms);
      w = u32(Math.imul(w, 69069) + 1);
    }
    this.passcount = STATE_SIZE;
  }

  private mtNum(): number {
    const t = this.mt;
    if (this.passcount >= STATE_SIZE) {
      let off = 397;
      for (let i = 0; i < STATE_SIZE - 1; i++) {
        if (i === 227) { off = -227; }
        const tmp = u32((t[i] & SMASK) | (t[i + 1] & LMASK));
        t[i] = u32((tmp >>> 1) ^ t[i + off] ^ DECISION[tmp & 1]);
      }
      const tmp = u32((t[0] & LMASK) | (t[STATE_SIZE - 1] & SMASK));
      t[STATE_SIZE - 1] = u32((tmp >>> 1) ^ t[396] ^ DECISION[tmp & 1]);
      this.passcount = 0;
    }
    let v = t[this.passcount++];
    v = u32(v ^ (v >>> 11));
    v = u32(v ^ ((v << 7) & 0x9d2c5680));
    v = u32(v ^ ((v << 15) & 0xefc60000));
    return u32((v >>> 18) ^ v);
  }

  private buildByteTable(table: Uint8Array, seed: number, size: number): void {
    for (let i = 0; i < size; i++) { table[i] = i; }
    this.initMt(seed & 0xffff);
    for (let i = size << 1; i--;) {
      const a = this.mtNum() % size;
      const b = this.mtNum() % size;
      [table[a], table[b]] = [table[b], table[a]];
    }
  }

  private buildSeeds(seed1: number, _seed2: number, _seed3: number): void {
    for (let i = 0; i < SIZES.length; i++) {
      const shift = 5 - i < 3 ? 0 : 5 - i;
      this.buildByteTable(this.enc[i], seed1 >>> shift, SIZES[i]);
      for (let j = 0; j < SIZES[i]; j++) { this.dec[i][this.enc[i][j]] = j; }
    }
  }

  /** A key-7 code: its address halves and the value's low half reseed the tables (gs3Update). */
  private update(addr: number, val: number): void {
    this.buildSeeds(addr & 0xffff, addr >>> 16, val & 0xffff);
  }

  /** Spreads 0x40 or 0x39 bits of (value, address) through a table (keys 1/2 second lines, key 2). */
  private static spread(table: Uint8Array, size: number, addr: number, val: number): [number, number] {
    let hi = 0;
    let lo = 0;
    for (let i = 0; i < size; i++) {
      const bit = i < 32 ? (val >>> i) & 1 : (addr >>> (i - 32)) & 1;
      if (bit) {
        if (table[i] < 32) { lo |= 1 << table[i]; } else { hi |= 1 << (table[i] - 32); }
      }
    }
    return [u32(hi), u32(lo)];
  }

  private static bytes(table: Uint8Array, w: number): number {
    return bytesToWord(table[getByte(w, 4)], table[getByte(w, 3)], table[getByte(w, 2)], table[getByte(w, 1)]);
  }

  decrypt(addr: number, val: number): [number, number] {
    const [h1, h2] = [HSEEDS[1], HSEEDS[2]];
    if (this.lineTwo) {
      this.lineTwo = false;
      switch (this.xkey) {
        case 1: case 2: {
          const [hi, lo] = Gs3.spread(this.dec[X1], SIZES[X1], u32(addr ^ (h1 << 2)), u32(val ^ (h1 << 13)));
          return [u32(hi ^ (h2 << 3)), u32(lo ^ h2)];
        }
        case 3: case 4: {
          const t = this.dec[K34];
          return [u32(Gs3.bytes(t, u32(addr ^ (h1 << 3))) ^ (h2 << 16)), u32(Gs3.bytes(t, u32(val ^ (h1 << 9))) ^ (h2 << 5))];
        }
        default: return [addr, val];
      }
    }
    const command = u32(addr & 0xfe000000);
    const key = (addr >>> 25) & 7;
    if (command >= 0x30000000 && command <= 0x6fffffff) { this.lineTwo = true; this.xkey = key; }
    if (command >>> 28 === 7) { return [addr, val]; }
    switch (key) {
      case 1: {
        const t = this.dec[K1];
        const tmp = u32((addr & 0x01ffffff) ^ (h1 << 8));
        let mask = 0;
        for (let i = 0; i < SIZES[K1]; i++) { mask |= ((tmp >>> i) & 1) << t[i]; }
        return [u32(((mask ^ h2) | command) & DECRYPT_MASK), val];
      }
      case 2: {
        const a = u32((addr & 0x01ffffff) ^ (h1 << 1));
        const [hi, lo] = Gs3.spread(this.dec[K2], SIZES[K2], a, u32(val ^ (h1 << 16)));
        return [u32(((hi ^ (h2 << 8)) | command) & DECRYPT_MASK), u32(lo ^ h2)];
      }
      case 3: {
        const t = this.dec[K34];
        const tmp = u32(addr ^ (h1 << 8));
        return [u32((((t[getByte(tmp, 1)] << 8) | t[getByte(tmp, 2)] | (tmp & 0xffff0000)) ^ (h2 << 4)) & DECRYPT_MASK), val];
      }
      case 4: {
        const t = this.dec[K34];
        const tmp = u32(addr ^ (h1 << 8));
        const a = u32((((t[getByte(tmp, 2)] << 8) | t[getByte(tmp, 1)] | (tmp & 0xffff0000)) ^ (h2 << 4)) & DECRYPT_MASK);
        return [a, u32(Gs3.bytes(t, u32(val ^ (h1 << 9))) ^ (h2 << 5))];
      }
      case 7: this.update(addr, val); return [addr, val];
      default: return [addr, val];
    }
  }

  /** Encrypts with the given key (1-7), or the key in the code's bits 25-27 when key is 0. */
  encrypt(addr: number, val: number, key: number): [number, number] {
    const [h1, h2] = [HSEEDS[1], HSEEDS[2]];
    const command = u32(addr & 0xfe000000);
    if (!(key > 0 && key < 8)) { key = (addr >>> 25) & 7; }
    if (this.lineTwo) {
      this.lineTwo = false;
      switch (this.xkey) {
        case 1: case 2: {
          const [hi, lo] = Gs3.spread(this.enc[X1], SIZES[X1], u32(addr ^ (h2 << 3)), u32(val ^ h2));
          return [u32(hi ^ (h1 << 2)), u32(lo ^ (h1 << 13))];
        }
        case 3: case 4: {
          const t = this.enc[K34];
          return [u32(Gs3.bytes(t, u32(addr ^ (h2 << 16))) ^ (h1 << 3)), u32(Gs3.bytes(t, u32(val ^ (h2 << 5))) ^ (h1 << 9))];
        }
        default: return [addr, val];
      }
    }
    if (command >= 0x30000000 && command <= 0x6fffffff) { this.lineTwo = true; this.xkey = key; }
    let a = addr;
    let v = val;
    switch (key) {
      case 1: {
        const t = this.enc[K1];
        const tmp = u32((addr & 0x01ffffff) ^ h2);
        let mask = 0;
        for (let i = 0; i < SIZES[K1]; i++) { mask |= ((tmp >>> i) & 1) << t[i]; }
        a = u32((mask ^ (h1 << 8)) | command);
        break;
      }
      case 2: {
        const [hi, lo] = Gs3.spread(this.enc[K2], SIZES[K2], u32((addr ^ (h2 << 8)) & 0x01ffffff), u32(val ^ h2));
        a = u32((hi ^ (h1 << 1)) | command);
        v = u32(lo ^ (h1 << 16));
        break;
      }
      case 3: {
        const t = this.enc[K34];
        const tmp = u32((addr & 0xf1ffffff) ^ (h2 << 4));
        a = u32(((t[getByte(tmp, 1)] << 8) | t[getByte(tmp, 2)] | (tmp & 0xffff0000)) ^ (h1 << 8));
        break;
      }
      case 4: {
        const t = this.enc[K34];
        const tmp = u32((addr & 0xf1ffffff) ^ (h2 << 4));
        a = u32(((t[getByte(tmp, 2)] << 8) | t[getByte(tmp, 1)] | (tmp & 0xffff0000)) ^ (h1 << 8));
        v = u32(Gs3.bytes(t, u32(val ^ (h2 << 5))) ^ (h1 << 9));
        break;
      }
      case 7: this.update(addr, val); break;
      default: break;
    }
    return [u32(a | (key << 25)), v];
  }

  /** Decrypts a cheat's words in place; "7" verifier lines (not second lines) are removed. */
  batchDecrypt(code: number[]): void {
    for (let i = 0; i + 1 < code.length;) {
      if (code[i] >>> 28 === 7 && !this.lineTwo) { code.splice(i, 2); continue; }
      [code[i], code[i + 1]] = this.decrypt(code[i], code[i + 1]);
      i += 2;
    }
  }

  batchEncrypt(code: number[], key: number): void {
    for (let i = 0; i + 1 < code.length; i += 2) { [code[i], code[i + 1]] = this.encrypt(code[i], code[i + 1], key); }
  }
}

/** GameShark v5: a "76" line with the CRC of the encrypted lines, first. */
export function gs3AddVerifier(code: number[]): void {
  code.unshift(u32(0x76000000 | (gs3Crc(code) << 4)), 0);
}
