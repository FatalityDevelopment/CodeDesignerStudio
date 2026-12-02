// The Medius flavour of RC4 that encrypts SCERT records (Code Designer's PS2_RC4.cs, from Horizon's
// RT.Cryptography): a reversed initial table, the record's 4-byte hash scrambled in before a 64-byte key schedule,
// and feedback from the plaintext. Each record is decrypted on its own, so any record can be read with the
// connection's key, and the hash (the first bytes of the plaintext's SHA-1) says whether the key was right.

const STATE = 256;
const KEY_LENGTH = 64;

function schedule(key: Uint8Array, hash: Uint8Array): Uint8Array {
  const s = new Uint8Array(STATE);
  for (let i = 0; i < STATE; i++) { s[i] = STATE - 1 - i; }
  let li = 0;
  let id = 0;
  let c = 0;
  do {
    const v = hash[id] + li;
    id = (id + 1) & 3;
    const t = s[c];
    li = (t + v) & 0xff;
    s[c] = s[li];
    s[li] = t;
    c = (c + 5) & 0xff;
  } while (c !== 0);
  li = 0;
  let k = 0;
  do {
    const kb = key[k] + li;
    k = (k + 1) & 0x3f;
    const t = s[c];
    li = (t + kb) & 0xff;
    s[c] = s[li];
    s[li] = t;
    c = (c + 3) & 0xff;
  } while (c !== 0);
  return s;
}

/** Whether a record hash says "encrypted" (zero means the payload is plaintext). */
export function hashIsSet(hash: Uint8Array): boolean {
  return !(hash[0] === 0 && hash[1] === 0 && hash[2] === 0 && (hash[3] & 0x1f) === 0);
}

/** A record's payload decrypted with a 64-byte key and the record's hash. */
export function decrypt(key: Uint8Array, hash: Uint8Array, data: Uint8Array): Uint8Array {
  if (key.length !== KEY_LENGTH) { throw new Error('A Medius RC4 key is 64 bytes.'); }
  const out = new Uint8Array(data.length);
  if (!hashIsSet(hash)) { out.set(data); return out; }
  const s = schedule(key, hash);
  let x = 0;
  let y = 0;
  for (let i = 0; i < data.length; i++) {
    y = (y + 5) & 0xff;
    const a = s[y];
    x = (a + x) & 0xff;
    s[y] = s[x];
    s[x] = a;
    const p = data[i] ^ s[(s[y] + a) & 0xff];
    out[i] = p;
    x = (s[p] + x) & 0xff;
  }
  return out;
}

/** A payload encrypted with a 64-byte key: the ciphertext and the record hash (cipher context 0-7 in its top bits). */
export function encrypt(key: Uint8Array, context: number, data: Uint8Array): { cipher: Uint8Array; hash: Uint8Array } {
  if (key.length !== KEY_LENGTH) { throw new Error('A Medius RC4 key is 64 bytes.'); }
  const hash = recordHash(data, context);
  const s = schedule(key, hash);
  const cipher = new Uint8Array(data.length);
  let x = 0;
  let y = 0;
  for (let i = 0; i < data.length; i++) {
    x = (x + 5) & 0xff;
    y = (y + s[x]) & 0xff;
    const t = s[x];
    s[x] = s[y];
    s[y] = t;
    cipher[i] = data[i] ^ s[(s[x] + s[y]) & 0xff];
    y = (s[data[i]] + y) & 0xff;
  }
  return { cipher, hash };
}

/** The 4-byte record hash: SHA-1's first bytes, the cipher context in the top 3 bits of the last. */
export function recordHash(data: Uint8Array, context: number): Uint8Array {
  const h = sha1(data).slice(0, 4);
  h[3] = (h[3] & 0x1f) | ((context & 7) << 5);
  return h;
}

/** Whether `plain` is what a record with this hash held (the hash bits the context does not use match). */
export function hashMatches(plain: Uint8Array, hash: Uint8Array): boolean {
  const h = sha1(plain);
  return h[0] === hash[0] && h[1] === hash[1] && h[2] === hash[2] && (h[3] & 0x1f) === (hash[3] & 0x1f);
}

/** SHA-1, synchronously (the dissector runs synchronously). */
export function sha1(data: Uint8Array): Uint8Array {
  const words = new Uint32Array((((data.length + 8) >> 6) + 1) * 16);
  for (let i = 0; i < data.length; i++) { words[i >> 2] |= data[i] << (24 - (i & 3) * 8); }
  words[data.length >> 2] |= 0x80 << (24 - (data.length & 3) * 8);
  const bits = data.length * 8;
  words[words.length - 1] = bits >>> 0;
  words[words.length - 2] = Math.floor(bits / 2 ** 32);
  let h0 = 0x67452301, h1 = 0xefcdab89, h2 = 0x98badcfe, h3 = 0x10325476, h4 = 0xc3d2e1f0;
  const w = new Uint32Array(80);
  const rol = (v: number, n: number) => (v << n) | (v >>> (32 - n));
  for (let block = 0; block < words.length; block += 16) {
    for (let i = 0; i < 16; i++) { w[i] = words[block + i]; }
    for (let i = 16; i < 80; i++) { w[i] = rol(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1); }
    let a = h0, b = h1, c = h2, d = h3, e = h4;
    for (let i = 0; i < 80; i++) {
      const f = i < 20 ? (b & c) | (~b & d) : i < 40 ? b ^ c ^ d : i < 60 ? (b & c) | (b & d) | (c & d) : b ^ c ^ d;
      const k = i < 20 ? 0x5a827999 : i < 40 ? 0x6ed9eba1 : i < 60 ? 0x8f1bbcdc : 0xca62c1d6;
      const t = (rol(a, 5) + f + e + k + w[i]) >>> 0;
      e = d; d = c; c = rol(b, 30) >>> 0; b = a; a = t;
    }
    h0 = (h0 + a) >>> 0; h1 = (h1 + b) >>> 0; h2 = (h2 + c) >>> 0; h3 = (h3 + d) >>> 0; h4 = (h4 + e) >>> 0;
  }
  const out = new Uint8Array(20);
  [h0, h1, h2, h3, h4].forEach((h, i) => { out[i * 4] = h >>> 24; out[i * 4 + 1] = h >>> 16; out[i * 4 + 2] = h >>> 8; out[i * 4 + 3] = h; });
  return out;
}
