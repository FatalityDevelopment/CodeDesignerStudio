// Action Replay (and Interact GameShark) v1 and v2 encryption: each byte of a code word is XORed, added or rotated
// with one of four seed tables, picked by a 4-byte seed. v1 uses a fixed seed; v2 lists start with a DEADFACE code
// whose value sets it. Ported from omniconvert's ar2.c (misfire, Pyriel; GPL-2.0-or-later).

export const AR1_SEED = 0x05100518;
export const AR2_KEY_ADDR = 0xdeadface;

const TABLES: readonly (readonly number[])[] = [
  [0x00, 0x1f, 0x9b, 0x69, 0xa5, 0x80, 0x90, 0xb2, 0xd7, 0x44, 0xec, 0x75, 0x3b, 0x62, 0x0c, 0xa3,
    0xa6, 0xe4, 0x1f, 0x4c, 0x05, 0xe4, 0x44, 0x6e, 0xd9, 0x5b, 0x34, 0xe6, 0x08, 0x31, 0x91, 0x72],
  [0x00, 0xae, 0xf3, 0x7b, 0x12, 0xc9, 0x83, 0xf0, 0xa9, 0x57, 0x50, 0x08, 0x04, 0x81, 0x02, 0x21,
    0x96, 0x09, 0x0f, 0x90, 0xc3, 0x62, 0x27, 0x21, 0x3b, 0x22, 0x4e, 0x88, 0xf5, 0xc5, 0x75, 0x91],
  [0x00, 0xe3, 0xa2, 0x45, 0x40, 0xe0, 0x09, 0xea, 0x42, 0x65, 0x1c, 0xc1, 0xeb, 0xb0, 0x69, 0x14,
    0x01, 0xd2, 0x8e, 0xfb, 0xfa, 0x86, 0x09, 0x95, 0x1b, 0x61, 0x14, 0x0e, 0x99, 0x21, 0xec, 0x40],
  [0x00, 0x25, 0x6d, 0x4f, 0xc5, 0xca, 0x04, 0x39, 0x3a, 0x7d, 0x0d, 0xf1, 0x43, 0x05, 0x71, 0x66,
    0x82, 0x31, 0x21, 0xd8, 0xfe, 0x4d, 0xc2, 0xc8, 0xcc, 0x09, 0xa0, 0x06, 0x49, 0xd5, 0xf1, 0x83],
];

const flip = (b: number) => ((b << 4) | (b >> 4)) & 0xff;
const bytesOf = (w: number) => [w & 0xff, (w >>> 8) & 0xff, (w >>> 16) & 0xff, w >>> 24];
const wordOf = (b: number[]) => ((b[0] & 0xff) | ((b[1] & 0xff) << 8) | ((b[2] & 0xff) << 16) | ((b[3] & 0xff) << 24)) >>> 0;

export function ar2Decrypt(code: number, type: number, seed: number): number {
  if (type === 7) {
    if (seed & 1) { type = 1; } else { return (~code) >>> 0; }
  }
  const t = (n: number, s = seed) => TABLES[n][s & 0x1f];
  const b = bytesOf(code);
  switch (type) {
    case 0: b[3] ^= t(0); b[2] ^= t(1); b[1] ^= t(2); b[0] ^= t(3); break;
    case 1: b[3] = flip(b[3]) ^ t(0); b[2] = flip(b[2]) ^ t(2); b[1] = flip(b[1]) ^ t(3); b[0] = flip(b[0]) ^ t(1); break;
    case 2: b[3] += t(0); b[2] += t(1); b[1] += t(2); b[0] += t(3); break;
    case 3: b[3] -= t(3); b[2] -= t(2); b[1] -= t(1); b[0] -= t(0); break;
    case 4: b[3] = (b[3] ^ t(0)) + t(0); b[2] = (b[2] ^ t(3)) + t(3); b[1] = (b[1] ^ t(1)) + t(1); b[0] = (b[0] ^ t(2)) + t(2); break;
    case 5: b[3] = ((b[3] - t(1)) & 0xff) ^ t(0); b[2] = ((b[2] - t(2)) & 0xff) ^ t(1); b[1] = ((b[1] - t(3)) & 0xff) ^ t(2); b[0] = ((b[0] - t(0)) & 0xff) ^ t(3); break;
    case 6: b[3] += t(0); b[2] -= t(1, seed + 1); b[1] += t(2, seed + 2); b[0] -= t(3, seed + 3); break;
    default: break;
  }
  return wordOf(b);
}

export function ar2Encrypt(code: number, type: number, seed: number): number {
  if (type === 7) {
    if (seed & 1) { type = 1; } else { return (~code) >>> 0; }
  }
  const t = (n: number, s = seed) => TABLES[n][s & 0x1f];
  const b = bytesOf(code);
  switch (type) {
    case 0: b[3] ^= t(0); b[2] ^= t(1); b[1] ^= t(2); b[0] ^= t(3); break;
    case 1: b[3] = flip(b[3] ^ t(0)); b[2] = flip(b[2] ^ t(2)); b[1] = flip(b[1] ^ t(3)); b[0] = flip(b[0] ^ t(1)); break;
    case 2: b[3] -= t(0); b[2] -= t(1); b[1] -= t(2); b[0] -= t(3); break;
    case 3: b[3] += t(3); b[2] += t(2); b[1] += t(1); b[0] += t(0); break;
    case 4: b[3] = ((b[3] - t(0)) & 0xff) ^ t(0); b[2] = ((b[2] - t(3)) & 0xff) ^ t(3); b[1] = ((b[1] - t(1)) & 0xff) ^ t(1); b[0] = ((b[0] - t(2)) & 0xff) ^ t(2); break;
    case 5: b[3] = (b[3] ^ t(0)) + t(1); b[2] = (b[2] ^ t(1)) + t(2); b[1] = (b[1] ^ t(2)) + t(3); b[0] = (b[0] ^ t(3)) + t(0); break;
    case 6: b[3] -= t(0); b[2] += t(1, seed + 1); b[1] -= t(2, seed + 2); b[0] += t(3, seed + 3); break;
    default: break;
  }
  return wordOf(b);
}

/** The current seed, as four bytes: [address type, address seed, value type, value seed]. */
export class Ar2Seed {
  private bytes = [0, 0, 0, 0];
  constructor(key = AR1_SEED) { this.set(key); }
  /** Sets it from a DEADFACE code's value (big-endian bytes of the key). */
  set(key: number): void { this.bytes = [key >>> 24, (key >>> 16) & 0xff, (key >>> 8) & 0xff, key & 0xff]; }
  get(): number { return ((this.bytes[0] << 24) | (this.bytes[1] << 16) | (this.bytes[2] << 8) | this.bytes[3]) >>> 0; }
  decrypt(addr: number, val: number): [number, number] {
    return [ar2Decrypt(addr, this.bytes[0], this.bytes[1]), ar2Decrypt(val, this.bytes[2], this.bytes[3])];
  }
  encrypt(addr: number, val: number): [number, number] {
    return [ar2Encrypt(addr, this.bytes[0], this.bytes[1]), ar2Encrypt(val, this.bytes[2], this.bytes[3])];
  }
}

/** Decrypts a cheat's words in place; a DEADFACE code sets the seed and is removed (ar2BatchDecrypt). */
export function ar2BatchDecrypt(code: number[], seed: Ar2Seed): void {
  for (let i = 0; i + 1 < code.length; i += 2) {
    [code[i], code[i + 1]] = seed.decrypt(code[i], code[i + 1]);
    if (code[i] === AR2_KEY_ADDR) {
      seed.set(code[i + 1]);
      code.splice(i, 2);
      i -= 2;
    }
  }
}

/** Encrypts a cheat's words in place; a DEADFACE code is encrypted with the old seed, then sets the new one. */
export function ar2BatchEncrypt(code: number[], seed: Ar2Seed): void {
  let next = 0xffffffff;
  for (let i = 0; i + 1 < code.length; i += 2) {
    if (code[i] === AR2_KEY_ADDR) { next = code[i + 1]; }
    [code[i], code[i + 1]] = seed.encrypt(code[i], code[i + 1]);
    if (next !== 0xffffffff) { seed.set(next); }
  }
}

/** AR1: everything with the fixed v1 seed, leaving the v2 seed alone. */
export function ar1BatchDecrypt(code: number[]): void {
  const seed = new Ar2Seed(AR1_SEED);
  for (let i = 0; i + 1 < code.length; i += 2) { [code[i], code[i + 1]] = seed.decrypt(code[i], code[i + 1]); }
}

export function ar1BatchEncrypt(code: number[]): void {
  const seed = new Ar2Seed(AR1_SEED);
  for (let i = 0; i + 1 < code.length; i += 2) { [code[i], code[i + 1]] = seed.encrypt(code[i], code[i + 1]); }
}

/**
 * Puts the key code (DEADFACE <seed>) before an enable code (one with an 8 or F command), unless there is one, and
 * goes back to the v1 seed for it (ar2AddKeyCode).
 */
export function ar2AddKeyCode(code: number[], seed: Ar2Seed): boolean {
  let enable = false;
  for (let i = 0; i < code.length && !enable; i += 2) {
    if (code[i] === AR2_KEY_ADDR) { return true; }
    const cmd = code[i] >>> 28;
    if (cmd === 0xf || cmd === 0x8) { enable = true; }
  }
  if (enable) {
    code.unshift(AR2_KEY_ADDR, seed.get());
    seed.set(AR1_SEED);
  }
  return enable;
}
