//! Action Replay MAX (`packs/ps2/src/cheats/omni/armax.ts`): codes written as 13 letters and digits
//! (XXXX-XXXX-XXXXX), a DES-like block cipher over each line, a verifier (the first line or lines: game id, code id,
//! region, a checksum nibble), and AR2 encryption (key 04030209) inside, after the verifier. Ported from
//! omniconvert's armax.c (Parasyte, Pyriel; GPL-2.0-or-later).

use std::sync::OnceLock;

use super::ar2::{Ar2Seed, ar2_batch_decrypt, ar2_batch_encrypt};
use super::armax_tables::*;

pub const ARMAX_AR2_KEY: u32 = 0x0403_0209;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRTUVWXYZ";

/// The 32 round keys.
fn seeds() -> &'static [u32; 32] {
    static SEEDS: OnceLock<[u32; 32]> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let mut seeds = [0u32; 32];
        let array0: Vec<u8> = GEN_TABLE0
            .iter()
            .map(|&g| {
                let g = usize::from(g) - 1;
                u8::from(GEN_SUB_TABLE[g >> 3] & GEN_TABLE1[g & 7] != 0)
            })
            .collect();
        for i in 0..16 {
            let mut array1 = [0u8; 0x38];
            let mut array2 = [0u32; 8];
            for (j, slot) in array1.iter_mut().enumerate() {
                let mut t = (usize::from(GEN_TABLE2[i]) + j) & 0xff;
                if j > 0x1b {
                    if t > 0x37 {
                        t -= 0x1c;
                    }
                } else if t > 0x1b {
                    t -= 0x1c;
                }
                *slot = array0[t];
            }
            for j in 0..0x30 {
                if array1[usize::from(GEN_TABLE3[j]) - 1] == 0 {
                    continue;
                }
                let t = j / 6;
                array2[t] |= u32::from(GEN_TABLE1[j - t * 6] >> 2);
            }
            seeds[i << 1] = (array2[0] << 24) | (array2[2] << 16) | (array2[4] << 8) | array2[6];
            seeds[(i << 1) + 1] =
                (array2[1] << 24) | (array2[3] << 16) | (array2[5] << 8) | array2[7];
        }
        let (mut i, mut j) = (0, 0x1f);
        while i < 16 {
            seeds.swap(i, j - 1);
            seeds.swap(i + 1, j);
            i += 2;
            j -= 2;
        }
        seeds
    })
}

fn round(x: u32, s1: u32, s2: u32) -> u32 {
    let t = x.rotate_right(4) ^ s1;
    let t2 = x ^ s2;
    let at = |table: &[u32; 64], v: u32, shift: u32| table[((v >> shift) & 0x3f) as usize];
    at(&TABLE6, t, 0)
        ^ at(&TABLE4, t, 8)
        ^ at(&TABLE2, t, 16)
        ^ at(&TABLE0, t, 24)
        ^ at(&TABLE7, t2, 0)
        ^ at(&TABLE5, t2, 8)
        ^ at(&TABLE3, t2, 16)
        ^ at(&TABLE1, t2, 24)
}

fn unscramble1(mut a: u32, mut v: u32) -> (u32, u32) {
    v = v.rotate_left(4);
    let mut t = (a ^ v) & 0xf0f0_f0f0;
    a ^= t;
    v = (v ^ t).rotate_right(0x14);
    t = (a ^ v) & 0xffff_0000;
    a ^= t;
    v = (v ^ t).rotate_right(0x12);
    t = (a ^ v) & 0x3333_3333;
    a ^= t;
    v = (v ^ t).rotate_right(6);
    t = (a ^ v) & 0x00ff_00ff;
    a ^= t;
    v = (v ^ t).rotate_left(9);
    t = (a ^ v) & 0xaaaa_aaaa;
    a = (a ^ t).rotate_left(1);
    v ^= t;
    (a, v)
}

fn unscramble2(mut a: u32, mut v: u32) -> (u32, u32) {
    v = v.rotate_right(1);
    let mut t = (a ^ v) & 0xaaaa_aaaa;
    v ^= t;
    a = (a ^ t).rotate_right(9);
    t = (a ^ v) & 0x00ff_00ff;
    v ^= t;
    a = (a ^ t).rotate_left(6);
    t = (a ^ v) & 0x3333_3333;
    v ^= t;
    a = (a ^ t).rotate_left(0x12);
    t = (a ^ v) & 0xffff_0000;
    v ^= t;
    a = (a ^ t).rotate_left(0x14);
    t = (a ^ v) & 0xf0f0_f0f0;
    v ^= t;
    a = (a ^ t).rotate_right(4);
    (a, v)
}

fn scramble1(mut a: u32, mut v: u32) -> (u32, u32) {
    a = a.rotate_left(4);
    let mut t = (a ^ v) & 0xf0f0_f0f0;
    v ^= t;
    a = (a ^ t).rotate_right(0x14);
    t = (a ^ v) & 0xffff_0000;
    v ^= t;
    a = (a ^ t).rotate_right(0x12);
    t = (a ^ v) & 0x3333_3333;
    v ^= t;
    a = (a ^ t).rotate_right(6);
    t = (a ^ v) & 0x00ff_00ff;
    v ^= t;
    a = (a ^ t).rotate_left(9);
    t = (a ^ v) & 0xaaaa_aaaa;
    v = (v ^ t).rotate_left(1);
    a ^= t;
    (a, v)
}

fn scramble2(mut a: u32, mut v: u32) -> (u32, u32) {
    a = a.rotate_right(1);
    let mut t = (a ^ v) & 0xaaaa_aaaa;
    a ^= t;
    v = (v ^ t).rotate_right(9);
    t = (a ^ v) & 0x00ff_00ff;
    a ^= t;
    v = (v ^ t).rotate_left(6);
    t = (a ^ v) & 0x3333_3333;
    a ^= t;
    v = (v ^ t).rotate_left(0x12);
    t = (a ^ v) & 0xffff_0000;
    a ^= t;
    v = (v ^ t).rotate_left(0x14);
    t = (a ^ v) & 0xf0f0_f0f0;
    a ^= t;
    v = (v ^ t).rotate_right(4);
    (a, v)
}

fn decrypt_line(code: &mut [u32], i: usize) {
    let s = seeds();
    let (mut a, mut v) = unscramble1(code[i].swap_bytes(), code[i + 1].swap_bytes());
    let mut k = 0;
    while k < 32 {
        a ^= round(v, s[k], s[k + 1]);
        k += 2;
        v ^= round(a, s[k], s[k + 1]);
        k += 2;
    }
    (a, v) = unscramble2(a, v);
    code[i] = v.swap_bytes();
    code[i + 1] = a.swap_bytes();
}

fn encrypt_line(code: &mut [u32], i: usize) {
    let s = seeds();
    let v = code[i].swap_bytes();
    let a = code[i + 1].swap_bytes();
    let (mut a, mut v) = scramble1(a, v);
    let mut k: i32 = 31;
    while k >= 0 {
        let at = k as usize;
        v ^= round(a, s[at - 1], s[at]);
        k -= 2;
        let at = k as usize;
        a ^= round(v, s[at - 1], s[at]);
        k -= 2;
    }
    (a, v) = scramble2(a, v);
    code[i] = a.swap_bytes();
    code[i + 1] = v.swap_bytes();
}

fn crc16(code: &[u32]) -> u32 {
    let mut ret: u32 = 0;
    for &w in code.iter().take(0x100) {
        for i in 0..4 {
            let b = ((w >> (i << 3)) ^ ret) & 0xff;
            ret = (u32::from(CRC_TABLE0[((b >> 4) & 0x0f) as usize])
                ^ u32::from(CRC_TABLE1[(b & 0x0f) as usize])
                ^ (ret >> 8))
                & 0xffff;
        }
    }
    ret
}

fn check_nibble(code: &[u32]) -> u32 {
    let t = crc16(code);
    ((t >> 12) ^ (t >> 8) ^ (t >> 4) ^ t) & 0x0f
}

/// Reads bits from the code words, most significant first (getbitstring).
struct BitReader<'a> {
    code: &'a [u32],
    word: usize,
    bit: u32,
}

impl BitReader<'_> {
    fn read(&mut self, len: u32) -> Option<u32> {
        let mut out: u32 = 0;
        for _ in 0..len {
            if self.bit > 0x1f {
                self.bit = 0;
                self.word += 1;
            }
            let w = *self.code.get(self.word)?;
            out = (out << 1) | ((w >> (0x1f - self.bit)) & 1);
            self.bit += 1;
        }
        Some(out)
    }
}

/// What the verifier says, once decrypted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmaxIds {
    pub game_id: u32,
    pub region: u32,
}

/// Decrypts every line; false when the checksum does not match (batchdecrypt).
fn batch_decrypt(code: &mut [u32]) -> (bool, ArmaxIds) {
    let mut i = 0;
    while i + 1 < code.len() {
        decrypt_line(code, i);
        i += 2;
    }
    let mut bits = BitReader {
        code,
        word: 0,
        bit: 4,
    };
    let game_id = bits.read(13).unwrap_or(0);
    bits.read(19);
    bits.read(1);
    bits.read(1);
    let region = bits.read(2).unwrap_or(0);
    let check = code[0] >> 28;
    code[0] &= 0x0fff_ffff;
    (check == check_nibble(code), ArmaxIds { game_id, region })
}

/// Puts the checksum in and encrypts every line; false when the first word's top nibble is not free.
fn batch_encrypt(code: &mut [u32]) -> bool {
    if code[0] >> 28 != 0 {
        return false;
    }
    code[0] |= check_nibble(code) << 28;
    let mut i = 0;
    while i + 1 < code.len() {
        encrypt_line(code, i);
        i += 2;
    }
    true
}

const EXPANSION_SIZES: [u32; 8] = [6, 10, 12, 19, 19, 8, 7, 32];

/// How many lines the verifier takes, from its bit string (armReadVerifier); None when it runs past the code.
pub fn verifier_lines(code: &[u32]) -> Option<usize> {
    let mut bits = BitReader {
        code,
        word: 1,
        bit: 8,
    };
    let mut term = bits.read(1)?;
    let mut count: i64 = 1;
    while term == 0 {
        let size_index = bits.read(3)? as usize;
        count += 3;
        bits.read(EXPANSION_SIZES[size_index])?;
        term = bits.read(1)?;
        count += i64::from(EXPANSION_SIZES[size_index]) + 1;
    }
    count -= 24;
    let mut lines = 1;
    while count > 0 {
        lines += 1;
        count -= 64;
    }
    Some(lines)
}

/// Decrypts an AR MAX cheat: lines, then the AR2 layer after the verifier. Returns the verifier's ids, or None.
pub fn decrypt_full(code: &mut Vec<u32>, seed: &mut Ar2Seed) -> Option<ArmaxIds> {
    let (ok, ids) = batch_decrypt(code);
    if !ok {
        return None;
    }
    let start = verifier_lines(code)? << 1;
    if code.len() > start {
        let mut body: Vec<u32> = code[start..].iter().map(|w| w.swap_bytes()).collect();
        seed.set(ARMAX_AR2_KEY);
        ar2_batch_decrypt(&mut body, seed);
        code.truncate(start);
        code.extend(body);
    }
    Some(ids)
}

/// Encrypts an AR MAX cheat (its verifier first): the AR2 layer after the verifier, then every line.
pub fn encrypt_full(code: &mut [u32], seed: &mut Ar2Seed) -> bool {
    let Some(lines) = verifier_lines(code) else {
        return false;
    };
    let start = lines << 1;
    if code.len() > start {
        seed.set(ARMAX_AR2_KEY);
        let body = &mut code[start..];
        ar2_batch_encrypt(body, seed);
        for w in body.iter_mut() {
            *w = w.swap_bytes();
        }
    }
    batch_encrypt(code)
}

/// A new verifier line: game id, a random code id, region, and whether it is a master (enable) code.
pub fn make_verifier(
    code: &[u32],
    game_id: u32,
    region: u32,
    random: &mut dyn FnMut() -> u32,
) -> [u32; 2] {
    let master = u32::from(code.iter().step_by(2).any(|w| w >> 25 == 0x62));
    let v0 = game_id.wrapping_shl(15) | (random() % 0x8000);
    let v1 = ((random() % 0x10) << 28) | 0x0080_0000 | (master << 27) | region.wrapping_shl(24);
    [v0, v1]
}

// ── Text ────────────────────────────────────────────────────────────────────

fn digit(c: u8) -> Option<u32> {
    ALPHABET
        .iter()
        .position(|&a| a == c.to_ascii_uppercase())
        .map(|p| p as u32)
}

/// Whether a (trimmed) line is an AR MAX code: XXXX-XXXX-XXXXX.
pub fn is_code(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() == 15
        && b[4] == b'-'
        && b[9] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, &c)| i == 4 || i == 9 || digit(c).is_some())
}

fn parity64(w0: u32, w1: u32) -> u32 {
    (w0.count_ones() + w1.count_ones()) & 1
}

/// XXXX-XXXX-XXXXX as two words (alphatobin; the parity character is not checked).
pub fn from_text(text: &str) -> [u32; 2] {
    let c: Vec<u32> = text
        .bytes()
        .filter(|&b| b != b'-')
        .map(|b| digit(b).unwrap_or(0))
        .collect();
    let mut w0: u32 = 0;
    for (i, &d) in c.iter().take(6).enumerate() {
        w0 |= d.wrapping_shl(((5 - i) * 5 + 2) as u32);
    }
    w0 |= c[6] >> 3;
    let mut w1: u32 = 0;
    for (i, &d) in c[6..12].iter().enumerate() {
        w1 |= d.wrapping_shl(((5 - i) * 5 + 4) as u32);
    }
    w1 |= c[12] >> 1;
    [w0, w1]
}

/// Two words as XXXX-XXXX-XXXXX (bintoalpha).
pub fn to_text(w0: u32, w1: u32) -> String {
    let mut c: Vec<u32> = (0..6).map(|i| (w0 >> ((5 - i) * 5 + 2)) & 0x1f).collect();
    c.push(((w0 << 3) | (w1 >> 29)) & 0x1f);
    c.extend((1..6).map(|i| (w1 >> ((5 - i) * 5 + 4)) & 0x1f));
    c.push(((w1 << 1) & 0x1e) | parity64(w0, w1));
    let s: String = c.iter().map(|&n| ALPHABET[n as usize] as char).collect();
    format!("{}-{}-{}", &s[..4], &s[4..8], &s[8..])
}
