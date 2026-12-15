//! Action Replay (and Interact GameShark) v1 and v2 encryption (`packs/ps2/src/cheats/omni/ar2.ts`): each byte of a
//! code word is XORed, added or rotated with one of four seed tables, picked by a 4-byte seed. v1 uses a fixed seed;
//! v2 lists start with a DEADFACE code whose value sets it. Ported from omniconvert's ar2.c (misfire, Pyriel;
//! GPL-2.0-or-later).

pub const AR1_SEED: u32 = 0x0510_0518;
pub const AR2_KEY_ADDR: u32 = 0xdead_face;

const TABLES: [[u8; 32]; 4] = [
    [
        0x00, 0x1f, 0x9b, 0x69, 0xa5, 0x80, 0x90, 0xb2, 0xd7, 0x44, 0xec, 0x75, 0x3b, 0x62, 0x0c,
        0xa3, 0xa6, 0xe4, 0x1f, 0x4c, 0x05, 0xe4, 0x44, 0x6e, 0xd9, 0x5b, 0x34, 0xe6, 0x08, 0x31,
        0x91, 0x72,
    ],
    [
        0x00, 0xae, 0xf3, 0x7b, 0x12, 0xc9, 0x83, 0xf0, 0xa9, 0x57, 0x50, 0x08, 0x04, 0x81, 0x02,
        0x21, 0x96, 0x09, 0x0f, 0x90, 0xc3, 0x62, 0x27, 0x21, 0x3b, 0x22, 0x4e, 0x88, 0xf5, 0xc5,
        0x75, 0x91,
    ],
    [
        0x00, 0xe3, 0xa2, 0x45, 0x40, 0xe0, 0x09, 0xea, 0x42, 0x65, 0x1c, 0xc1, 0xeb, 0xb0, 0x69,
        0x14, 0x01, 0xd2, 0x8e, 0xfb, 0xfa, 0x86, 0x09, 0x95, 0x1b, 0x61, 0x14, 0x0e, 0x99, 0x21,
        0xec, 0x40,
    ],
    [
        0x00, 0x25, 0x6d, 0x4f, 0xc5, 0xca, 0x04, 0x39, 0x3a, 0x7d, 0x0d, 0xf1, 0x43, 0x05, 0x71,
        0x66, 0x82, 0x31, 0x21, 0xd8, 0xfe, 0x4d, 0xc2, 0xc8, 0xcc, 0x09, 0xa0, 0x06, 0x49, 0xd5,
        0xf1, 0x83,
    ],
];

fn flip(b: u8) -> u8 {
    b.rotate_left(4)
}

fn t(n: usize, seed: u32) -> u8 {
    TABLES[n][(seed & 0x1f) as usize]
}

pub fn ar2_decrypt(code: u32, mut kind: u8, seed: u8) -> u32 {
    if kind == 7 {
        if seed & 1 != 0 {
            kind = 1;
        } else {
            return !code;
        }
    }
    let s = u32::from(seed);
    let mut b = code.to_le_bytes();
    match kind {
        0 => {
            b[3] ^= t(0, s);
            b[2] ^= t(1, s);
            b[1] ^= t(2, s);
            b[0] ^= t(3, s);
        }
        1 => {
            b[3] = flip(b[3]) ^ t(0, s);
            b[2] = flip(b[2]) ^ t(2, s);
            b[1] = flip(b[1]) ^ t(3, s);
            b[0] = flip(b[0]) ^ t(1, s);
        }
        2 => {
            b[3] = b[3].wrapping_add(t(0, s));
            b[2] = b[2].wrapping_add(t(1, s));
            b[1] = b[1].wrapping_add(t(2, s));
            b[0] = b[0].wrapping_add(t(3, s));
        }
        3 => {
            b[3] = b[3].wrapping_sub(t(3, s));
            b[2] = b[2].wrapping_sub(t(2, s));
            b[1] = b[1].wrapping_sub(t(1, s));
            b[0] = b[0].wrapping_sub(t(0, s));
        }
        4 => {
            b[3] = (b[3] ^ t(0, s)).wrapping_add(t(0, s));
            b[2] = (b[2] ^ t(3, s)).wrapping_add(t(3, s));
            b[1] = (b[1] ^ t(1, s)).wrapping_add(t(1, s));
            b[0] = (b[0] ^ t(2, s)).wrapping_add(t(2, s));
        }
        5 => {
            b[3] = b[3].wrapping_sub(t(1, s)) ^ t(0, s);
            b[2] = b[2].wrapping_sub(t(2, s)) ^ t(1, s);
            b[1] = b[1].wrapping_sub(t(3, s)) ^ t(2, s);
            b[0] = b[0].wrapping_sub(t(0, s)) ^ t(3, s);
        }
        6 => {
            b[3] = b[3].wrapping_add(t(0, s));
            b[2] = b[2].wrapping_sub(t(1, s + 1));
            b[1] = b[1].wrapping_add(t(2, s + 2));
            b[0] = b[0].wrapping_sub(t(3, s + 3));
        }
        _ => {}
    }
    u32::from_le_bytes(b)
}

pub fn ar2_encrypt(code: u32, mut kind: u8, seed: u8) -> u32 {
    if kind == 7 {
        if seed & 1 != 0 {
            kind = 1;
        } else {
            return !code;
        }
    }
    let s = u32::from(seed);
    let mut b = code.to_le_bytes();
    match kind {
        0 => {
            b[3] ^= t(0, s);
            b[2] ^= t(1, s);
            b[1] ^= t(2, s);
            b[0] ^= t(3, s);
        }
        1 => {
            b[3] = flip(b[3] ^ t(0, s));
            b[2] = flip(b[2] ^ t(2, s));
            b[1] = flip(b[1] ^ t(3, s));
            b[0] = flip(b[0] ^ t(1, s));
        }
        2 => {
            b[3] = b[3].wrapping_sub(t(0, s));
            b[2] = b[2].wrapping_sub(t(1, s));
            b[1] = b[1].wrapping_sub(t(2, s));
            b[0] = b[0].wrapping_sub(t(3, s));
        }
        3 => {
            b[3] = b[3].wrapping_add(t(3, s));
            b[2] = b[2].wrapping_add(t(2, s));
            b[1] = b[1].wrapping_add(t(1, s));
            b[0] = b[0].wrapping_add(t(0, s));
        }
        4 => {
            b[3] = b[3].wrapping_sub(t(0, s)) ^ t(0, s);
            b[2] = b[2].wrapping_sub(t(3, s)) ^ t(3, s);
            b[1] = b[1].wrapping_sub(t(1, s)) ^ t(1, s);
            b[0] = b[0].wrapping_sub(t(2, s)) ^ t(2, s);
        }
        5 => {
            b[3] = (b[3] ^ t(0, s)).wrapping_add(t(1, s));
            b[2] = (b[2] ^ t(1, s)).wrapping_add(t(2, s));
            b[1] = (b[1] ^ t(2, s)).wrapping_add(t(3, s));
            b[0] = (b[0] ^ t(3, s)).wrapping_add(t(0, s));
        }
        6 => {
            b[3] = b[3].wrapping_sub(t(0, s));
            b[2] = b[2].wrapping_add(t(1, s + 1));
            b[1] = b[1].wrapping_sub(t(2, s + 2));
            b[0] = b[0].wrapping_add(t(3, s + 3));
        }
        _ => {}
    }
    u32::from_le_bytes(b)
}

/// The current seed, as four bytes: address type, address seed, value type, value seed.
#[derive(Clone, Copy, Debug)]
pub struct Ar2Seed([u8; 4]);

impl Ar2Seed {
    pub fn new(key: u32) -> Self {
        Self(key.to_be_bytes())
    }

    /// Sets it from a DEADFACE code's value (big-endian bytes of the key).
    pub fn set(&mut self, key: u32) {
        self.0 = key.to_be_bytes();
    }

    pub fn get(&self) -> u32 {
        u32::from_be_bytes(self.0)
    }

    pub fn decrypt(&self, addr: u32, val: u32) -> (u32, u32) {
        let b = self.0;
        (ar2_decrypt(addr, b[0], b[1]), ar2_decrypt(val, b[2], b[3]))
    }

    pub fn encrypt(&self, addr: u32, val: u32) -> (u32, u32) {
        let b = self.0;
        (ar2_encrypt(addr, b[0], b[1]), ar2_encrypt(val, b[2], b[3]))
    }
}

/// Decrypts a cheat's words in place; a DEADFACE code sets the seed and is removed (ar2BatchDecrypt).
pub fn ar2_batch_decrypt(code: &mut Vec<u32>, seed: &mut Ar2Seed) {
    let mut i = 0;
    while i + 1 < code.len() {
        (code[i], code[i + 1]) = seed.decrypt(code[i], code[i + 1]);
        if code[i] == AR2_KEY_ADDR {
            seed.set(code[i + 1]);
            code.drain(i..i + 2);
            continue;
        }
        i += 2;
    }
}

/// Encrypts a cheat's words in place; a DEADFACE code is encrypted with the old seed, then sets the new one.
pub fn ar2_batch_encrypt(code: &mut [u32], seed: &mut Ar2Seed) {
    let mut next = 0xffff_ffff;
    let mut i = 0;
    while i + 1 < code.len() {
        if code[i] == AR2_KEY_ADDR {
            next = code[i + 1];
        }
        (code[i], code[i + 1]) = seed.encrypt(code[i], code[i + 1]);
        if next != 0xffff_ffff {
            seed.set(next);
        }
        i += 2;
    }
}

/// AR1: everything with the fixed v1 seed, leaving the v2 seed alone.
pub fn ar1_batch_decrypt(code: &mut [u32]) {
    let seed = Ar2Seed::new(AR1_SEED);
    for pair in code.as_chunks_mut::<2>().0 {
        (pair[0], pair[1]) = seed.decrypt(pair[0], pair[1]);
    }
}

pub fn ar1_batch_encrypt(code: &mut [u32]) {
    let seed = Ar2Seed::new(AR1_SEED);
    for pair in code.as_chunks_mut::<2>().0 {
        (pair[0], pair[1]) = seed.encrypt(pair[0], pair[1]);
    }
}

/// Puts the key code (DEADFACE <seed>) before an enable code (one with an 8 or F command), unless there is one, and
/// goes back to the v1 seed for it (ar2AddKeyCode).
pub fn ar2_add_key_code(code: &mut Vec<u32>, seed: &mut Ar2Seed) -> bool {
    let mut enable = false;
    let mut i = 0;
    while i < code.len() && !enable {
        if code[i] == AR2_KEY_ADDR {
            return true;
        }
        let cmd = code[i] >> 28;
        if cmd == 0xf || cmd == 0x8 {
            enable = true;
        }
        i += 2;
    }
    if enable {
        code.splice(0..0, [AR2_KEY_ADDR, seed.get()]);
        seed.set(AR1_SEED);
    }
    enable
}
