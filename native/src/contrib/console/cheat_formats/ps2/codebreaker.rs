//! CodeBreaker PS2 code encryption (`packs/ps2/src/cheats/codebreaker.ts`): v1 (versions 1 to 6) and v7 (version 7
//! and later, keyed by "beefcodes"). Ported from cb2util's cb2_crypto.c and cheats_common.c (Copyright (C) 2006-2013
//! Mathias Lafeldt, MIT License: see the pack's fixtures/README.md), and checked against its test fixtures.
//!
//! A code list starts raw (unencrypted) or v1-encrypted; a BEEFC0DE (or BEEFC0DF) code switches it to v7, keyed by
//! the code's value. Lists usually carry it v1-encrypted: B4336FA9 4DFEFB79 is BEEFC0DE 00000000. Whole lists are
//! converted by the engine.

use super::cb_tables::{CB1_SEEDS, CB7_DEFAULT_KEY, CB7_DEFAULT_SEEDS};

const BEEFCODE: u32 = 0xbeef_c0de;

pub fn is_beefcode(addr: u32) -> bool {
    addr & 0xffff_fffe == BEEFCODE
}

// ── v1 ──────────────────────────────────────────────────────────────────────

pub fn cb1_encrypt(addr: u32, val: u32) -> (u32, u32) {
    let cmd = (addr >> 28) as usize;
    let top = addr & 0xff00_0000;
    let a = ((addr & 0xff) << 16) | ((addr >> 8) & 0xffff);
    let a = (top | (a.wrapping_add(CB1_SEEDS[1][cmd]) & 0x00ff_ffff)) ^ CB1_SEEDS[0][cmd];
    let v = if cmd > 2 {
        a ^ val.wrapping_add(CB1_SEEDS[2][cmd])
    } else {
        val
    };
    (a, v)
}

pub fn cb1_decrypt(addr: u32, val: u32) -> (u32, u32) {
    let cmd = (addr >> 28) as usize;
    let v = if cmd > 2 {
        (addr ^ val).wrapping_sub(CB1_SEEDS[2][cmd])
    } else {
        val
    };
    let tmp = addr ^ CB1_SEEDS[0][cmd];
    let a = tmp.wrapping_sub(CB1_SEEDS[1][cmd]);
    (
        (tmp & 0xff00_0000) | ((a & 0xffff) << 8) | ((a >> 16) & 0xff),
        v,
    )
}

// ── v7 building blocks ──────────────────────────────────────────────────────

/// ARCFOUR (RC4): a key schedule, then a keystream XORed over the data.
struct Arc4 {
    perm: [u8; 256],
    i: u8,
    j: u8,
}

impl Arc4 {
    fn new(key: &[u8]) -> Self {
        let mut perm = [0u8; 256];
        for (n, p) in perm.iter_mut().enumerate() {
            *p = n as u8;
        }
        let mut j: u8 = 0;
        for n in 0..256 {
            j = j.wrapping_add(perm[n]).wrapping_add(key[n % key.len()]);
            perm.swap(n, usize::from(j));
        }
        Self { perm, i: 0, j: 0 }
    }

    fn crypt(&mut self, data: &mut [u8]) {
        for d in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.perm[usize::from(self.i)]);
            self.perm.swap(usize::from(self.i), usize::from(self.j));
            let k = self.perm[usize::from(self.i)].wrapping_add(self.perm[usize::from(self.j)]);
            *d ^= self.perm[usize::from(k)];
        }
    }
}

/// The inverse of an odd x, modulo 2^32 (Newton's method, as cb2util).
pub fn mod_inverse(x: u32) -> u32 {
    let mut y = x;
    for _ in 0..4 {
        y = y.wrapping_mul(2u32.wrapping_sub(y.wrapping_mul(x)));
    }
    y
}

const RSA_MODULUS: u64 = 0xffff_ffff_ffff_fff5;
const RSA_DEC_KEY: u64 = 11;
const RSA_ENC_KEY: u64 = 2_682_110_966_135_737_091;

fn pow_mod(base: u64, mut exp: u64, modulus: u64) -> u64 {
    let m = u128::from(modulus);
    let mut result: u128 = 1;
    let mut base = u128::from(base) % m;
    while exp > 0 {
        if exp & 1 != 0 {
            result = result * base % m;
        }
        base = base * base % m;
        exp >>= 1;
    }
    result as u64
}

/// The code as one 64-bit number raised to the key, when it is below the modulus (else unchanged).
fn rsa(addr: u32, val: u32, key: u64) -> (u32, u32) {
    let code = (u64::from(addr) << 32) | u64::from(val);
    if code >= RSA_MODULUS {
        return (addr, val);
    }
    let out = pow_mod(code, key, RSA_MODULUS);
    ((out >> 32) as u32, out as u32)
}

fn words_to_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

// ── A code list's cipher state ──────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Raw,
    V1,
    V7,
}

/// How many lines a code of this command takes (multi-line codes keep their mode).
fn code_lines(addr: u32) -> i32 {
    let cmd = addr >> 28;
    if !(3..=6).contains(&cmd) {
        return 1;
    }
    if cmd == 3 {
        return if addr & 0x0040_0000 != 0 { 2 } else { 1 };
    }
    2
}

/// The cipher state across one game's code list (cb2util's globals, reset per game).
pub struct CodeBreaker {
    seeds: [u8; 5 * 256],
    key: [u32; 5],
    mode: Mode,
    v7_init: bool,
    beefcodf: bool,
    lines: i32,
}

impl Default for CodeBreaker {
    fn default() -> Self {
        Self {
            seeds: [0; 5 * 256],
            key: [0; 5],
            mode: Mode::Raw,
            v7_init: false,
            beefcodf: false,
            lines: 0,
        }
    }
}

impl CodeBreaker {
    fn seed_word(&self, table: usize, i: usize) -> u32 {
        let o = table * 256 + i * 4;
        u32::from_le_bytes([
            self.seeds[o],
            self.seeds[o + 1],
            self.seeds[o + 2],
            self.seeds[o + 3],
        ])
    }

    fn key_bytes(&self) -> Vec<u8> {
        words_to_bytes(&self.key)
    }

    fn key_from_seeds(&mut self, val: u32) {
        let p = val.to_le_bytes().map(usize::from);
        let s = |t: usize, i: usize| u32::from(self.seeds[t * 256 + i]);
        let k0 = (s(3, p[3]) << 24) | (s(2, p[2]) << 16) | (s(1, p[1]) << 8) | s(0, p[0]);
        let k1 = (s(0, p[3]) << 24) | (s(3, p[2]) << 16) | (s(2, p[1]) << 8) | s(1, p[0]);
        let k2 = (s(1, p[3]) << 24) | (s(0, p[2]) << 16) | (s(3, p[1]) << 8) | s(2, p[0]);
        let k3 = (s(2, p[3]) << 24) | (s(1, p[2]) << 16) | (s(0, p[1]) << 8) | s(3, p[0]);
        self.key[..4].copy_from_slice(&[k0, k1, k2, k3]);
    }

    /// A beefcode's value sets up (init) or changes the key and seeds.
    fn beefcode(&mut self, init: bool, val: u32) {
        if init {
            self.beefcodf = false;
            self.key = CB7_DEFAULT_KEY;
            if val != 0 {
                self.seeds = CB7_DEFAULT_SEEDS;
                self.key_from_seeds(val);
            } else {
                self.seeds = [0; 5 * 256];
            }
        } else if val != 0 {
            self.key_from_seeds(val);
        } else {
            self.seeds = [0; 5 * 256];
            self.key[..4].fill(0);
        }
        // The key encrypts each seed table, and itself for the next.
        for i in 0..5 {
            let key_bytes = self.key_bytes();
            let mut rc4 = Arc4::new(&key_bytes);
            rc4.crypt(&mut self.seeds[i * 256..(i + 1) * 256]);
            let mut next = key_bytes;
            rc4.crypt(&mut next);
            for (k, chunk) in next.as_chunks::<4>().0.iter().enumerate() {
                self.key[k] = u32::from_le_bytes(*chunk);
            }
        }
    }

    fn rc4_code(&self, addr: u32, val: u32) -> (u32, u32) {
        let mut code = words_to_bytes(&[addr, val]);
        Arc4::new(&self.key_bytes()).crypt(&mut code);
        (
            u32::from_le_bytes(code[..4].try_into().unwrap()),
            u32::from_le_bytes(code[4..].try_into().unwrap()),
        )
    }

    /// After a BEEFC0DF, the next code's (decrypted) words re-encrypt the seeds.
    fn reseed(&mut self, addr: u32, val: u32) {
        Arc4::new(&words_to_bytes(&[addr, val])).crypt(&mut self.seeds);
        self.beefcodf = false;
    }

    fn cb7_encrypt(&mut self, addr: u32, val: u32) -> (u32, u32) {
        let mut a = addr.wrapping_mul(self.key[0].wrapping_sub(self.key[1]) | 1);
        let mut v = val.wrapping_mul(self.key[2].wrapping_add(self.key[3]) | 1);
        (a, v) = self.rc4_code(a, v);
        (a, v) = rsa(a, v, RSA_ENC_KEY);
        for i in 0..64 {
            a = (a.wrapping_add(self.seed_word(2, i)) ^ self.seed_word(0, i))
                .wrapping_sub(v ^ self.seed_word(4, i));
            v = (v.wrapping_sub(self.seed_word(3, i)) ^ self.seed_word(1, i))
                .wrapping_add(a ^ self.seed_word(4, i));
        }
        if is_beefcode(addr) {
            self.beefcode(false, val);
        } else if self.beefcodf {
            self.reseed(addr, val);
        }
        (a, v)
    }

    fn cb7_decrypt(&mut self, addr: u32, val: u32) -> (u32, u32) {
        let (mut a, mut v) = (addr, val);
        for i in (0..64).rev() {
            v = (v.wrapping_sub(a ^ self.seed_word(4, i)) ^ self.seed_word(1, i))
                .wrapping_add(self.seed_word(3, i));
            a = (a.wrapping_add(v ^ self.seed_word(4, i)) ^ self.seed_word(0, i))
                .wrapping_sub(self.seed_word(2, i));
        }
        (a, v) = rsa(a, v, RSA_DEC_KEY);
        (a, v) = self.rc4_code(a, v);
        a = a.wrapping_mul(mod_inverse(self.key[0].wrapping_sub(self.key[1]) | 1));
        v = v.wrapping_mul(mod_inverse(self.key[2].wrapping_add(self.key[3]) | 1));
        if self.beefcodf {
            self.reseed(a, v);
        } else if is_beefcode(a) {
            self.beefcode(false, v);
        }
        (a, v)
    }

    /// A beefcode turns v7 on (keyed by its value); BEEFC0DF also reseeds with the next code.
    fn saw_beefcode(&mut self, addr: u32, val: u32) {
        self.beefcode(!self.v7_init, val);
        self.v7_init = true;
        self.mode = Mode::V7;
        self.beefcodf = addr & 1 == 1;
    }

    /// Starts in v7 with the common key (BEEFC0DE 00000000) already applied, as "CodeBreaker V7 Common" lists do.
    pub fn set_common_v7(&mut self) {
        self.mode = Mode::V7;
        self.beefcode(true, 0);
        self.v7_init = true;
        self.beefcodf = false;
        self.lines = 0;
    }

    /// Encrypts the next code of a list (v1 until a beefcode, v7 after).
    pub fn encrypt(&mut self, addr: u32, val: u32) -> (u32, u32) {
        let out = if self.mode == Mode::V7 {
            self.cb7_encrypt(addr, val)
        } else {
            cb1_encrypt(addr, val)
        };
        if is_beefcode(addr) {
            self.saw_beefcode(addr, val);
        }
        out
    }

    /// Decrypts the next code of a list, telling raw from v1 codes as it goes (cb2util's cb_decrypt_code2).
    pub fn decrypt(&mut self, addr: u32, val: u32) -> (u32, u32) {
        let (mut a, mut v) = (addr, val);
        if self.mode != Mode::V7 {
            if self.lines == 0 {
                if (a >> 24) & 0x0e != 0 {
                    if is_beefcode(a) {
                        // A raw beefcode is left alone.
                        return (a, v);
                    }
                    self.mode = Mode::V1;
                    (a, v) = cb1_decrypt(a, v);
                } else {
                    self.mode = Mode::Raw;
                }
                self.lines = code_lines(a) - 1;
            } else {
                self.lines -= 1;
                if self.mode == Mode::Raw {
                    return (a, v);
                }
                (a, v) = cb1_decrypt(a, v);
            }
        } else {
            (a, v) = self.cb7_decrypt(a, v);
            if self.lines == 0 {
                self.lines = code_lines(a);
                if self.lines == 1 && a == 0xffff_ffff {
                    self.lines = 0;
                    return (a, v);
                }
            }
            self.lines -= 1;
        }
        if is_beefcode(a) {
            self.saw_beefcode(a, v);
            self.lines = 1;
        }
        (a, v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_common_v7_key_as_b4336fa9_4dfefb79() {
        assert_eq!(cb1_encrypt(0xbeef_c0de, 0), (0xb433_6fa9, 0x4dfe_fb79));
        assert_eq!(cb1_decrypt(0xb433_6fa9, 0x4dfe_fb79), (0xbeef_c0de, 0));
    }

    #[test]
    fn round_trips_every_v1_command_and_values() {
        for cmd in 0..16u32 {
            let addr = (cmd << 28) | 0x012_3456;
            let (a, v) = cb1_encrypt(addr, 0xdead_beef);
            assert_eq!(cb1_decrypt(a, v), (addr, 0xdead_beef));
        }
    }

    #[test]
    fn inverts_odd_numbers_modulo_2_32() {
        for x in [1u32, 3, 0xbeef_c0df, 0xffff_ffff, 0x1234_5679] {
            assert_eq!(x.wrapping_mul(mod_inverse(x)), 1);
        }
    }

    #[test]
    fn leaves_raw_codes_alone() {
        assert_eq!(
            CodeBreaker::default().decrypt(0x201f_6024, 0),
            (0x201f_6024, 0)
        );
    }
}
