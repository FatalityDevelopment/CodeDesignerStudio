//! GameShark v3+ / Xploder v4+ encryption (`packs/ps2/src/cheats/omni/gs3.ts`): each code carries its key (1-4, bits
//! 25-27 of the address); keys shuffle bits or bytes through seed tables built with an adapted Mersenne Twister, and
//! two-line code types encrypt their second line with a second scheme. Key 7 codes reseed. GameShark v5 adds a "76"
//! verifier line holding a CRC. Ported from omniconvert's gs3.c (Pyriel; GPL-2.0-or-later).

const STATE_SIZE: usize = 624;
const SMASK: u32 = 0x8000_0000;
const LMASK: u32 = 0x7fff_ffff;
const DECISION: [u32; 2] = [0, 0x9908_b0df];
const HSEEDS: [u32; 3] = [0x6c27, 0x1d38, 0x7fe1];
const DECRYPT_MASK: u32 = 0xf1ff_ffff;
/// Table sizes, by table: X1 (second lines of keys 1-2), key 2, key 1, keys 3-4 and their second lines.
const SIZES: [usize; 4] = [0x40, 0x39, 0x19, 0x100];
const X1: usize = 0;
const K2: usize = 1;
const K1: usize = 2;
const K34: usize = 3;

fn get_byte(w: u32, n: u32) -> usize {
    ((w >> ((n - 1) << 3)) & 0xff) as usize
}

fn bytes_to_word(a: u8, b: u8, c: u8, d: u8) -> u32 {
    u32::from_be_bytes([a, b, c, d])
}

/// The CRC of code words as the outside world writes them (big-endian), CCITT 16-bit (GameShark v5 verifiers).
pub fn crc(code: &[u32]) -> u32 {
    let table: Vec<u32> = (0..256u32)
        .map(|i| {
            let mut v = i << 8;
            for _ in 0..8 {
                v = if v & 0x8000 != 0 {
                    ((v << 1) ^ 0x1021) & 0xffff
                } else {
                    (v << 1) & 0xffff
                };
            }
            v
        })
        .collect();
    let mut crc: u32 = 0;
    for w in code {
        for b in w.to_be_bytes() {
            crc = ((crc << 8) ^ table[(((crc >> 8) ^ u32::from(b)) & 0xff) as usize]) & 0xffff;
        }
    }
    crc
}

/// The encryption state: seed tables (rebuilt by key-7 codes) and whether the next line is a second line.
pub struct Gs3 {
    mt: [u32; STATE_SIZE],
    passcount: usize,
    enc: [[u8; 256]; 4],
    dec: [[u8; 256]; 4],
    line_two: bool,
    xkey: u32,
}

impl Gs3 {
    pub fn new() -> Self {
        let mut g = Self {
            mt: [0; STATE_SIZE],
            passcount: STATE_SIZE,
            enc: [[0; 256]; 4],
            dec: [[0; 256]; 4],
            line_two: false,
            xkey: 0,
        };
        g.build_seeds(HSEEDS[0]);
        g
    }

    fn init_mt(&mut self, seed: u32) {
        let mut w = seed;
        for slot in self.mt.iter_mut().take(STATE_SIZE) {
            let ms = w & 0xffff_0000;
            w = w.wrapping_mul(69069).wrapping_add(1);
            let ls = w & 0xffff_0000;
            *slot = (ls >> 16) | ms;
            w = w.wrapping_mul(69069).wrapping_add(1);
        }
        self.passcount = STATE_SIZE;
    }

    fn mt_num(&mut self) -> u32 {
        let t = &mut self.mt;
        if self.passcount >= STATE_SIZE {
            for i in 0..STATE_SIZE - 1 {
                let other = if i < 227 { i + 397 } else { i - 227 };
                let tmp = (t[i] & SMASK) | (t[i + 1] & LMASK);
                t[i] = (tmp >> 1) ^ t[other] ^ DECISION[(tmp & 1) as usize];
            }
            let tmp = (t[0] & LMASK) | (t[STATE_SIZE - 1] & SMASK);
            t[STATE_SIZE - 1] = (tmp >> 1) ^ t[396] ^ DECISION[(tmp & 1) as usize];
            self.passcount = 0;
        }
        let mut v = t[self.passcount];
        self.passcount += 1;
        v ^= v >> 11;
        v ^= (v << 7) & 0x9d2c_5680;
        v ^= (v << 15) & 0xefc6_0000;
        (v >> 18) ^ v
    }

    fn build_byte_table(&mut self, table: usize, seed: u32, size: usize) {
        for (i, slot) in self.enc[table].iter_mut().take(size).enumerate() {
            *slot = i as u8;
        }
        self.init_mt(seed & 0xffff);
        for _ in 0..size << 1 {
            let a = self.mt_num() as usize % size;
            let b = self.mt_num() as usize % size;
            self.enc[table].swap(a, b);
        }
    }

    fn build_seeds(&mut self, seed1: u32) {
        for (i, &size) in SIZES.iter().enumerate() {
            let shift = if 5 - i < 3 { 0 } else { 5 - i };
            self.build_byte_table(i, seed1 >> shift, size);
            for j in 0..size {
                self.dec[i][usize::from(self.enc[i][j])] = j as u8;
            }
        }
    }

    /// A key-7 code: its address's low half reseeds the tables (gs3Update).
    fn update(&mut self, addr: u32) {
        self.build_seeds(addr & 0xffff);
    }

    /// Spreads 0x40 or 0x39 bits of (value, address) through a table (keys 1/2 second lines, key 2).
    fn spread(table: &[u8; 256], size: usize, addr: u32, val: u32) -> (u32, u32) {
        let (mut hi, mut lo) = (0u32, 0u32);
        for (i, &to) in table.iter().enumerate().take(size) {
            let bit = if i < 32 {
                (val >> i) & 1
            } else {
                (addr >> (i - 32)) & 1
            };
            if bit != 0 {
                if to < 32 {
                    lo |= 1 << to;
                } else {
                    hi |= 1 << (to - 32);
                }
            }
        }
        (hi, lo)
    }

    fn bytes(table: &[u8; 256], w: u32) -> u32 {
        bytes_to_word(
            table[get_byte(w, 4)],
            table[get_byte(w, 3)],
            table[get_byte(w, 2)],
            table[get_byte(w, 1)],
        )
    }

    pub fn decrypt(&mut self, addr: u32, val: u32) -> (u32, u32) {
        let (h1, h2) = (HSEEDS[1], HSEEDS[2]);
        if self.line_two {
            self.line_two = false;
            return match self.xkey {
                1 | 2 => {
                    let (hi, lo) =
                        Self::spread(&self.dec[X1], SIZES[X1], addr ^ (h1 << 2), val ^ (h1 << 13));
                    (hi ^ (h2 << 3), lo ^ h2)
                }
                3 | 4 => {
                    let t = &self.dec[K34];
                    (
                        Self::bytes(t, addr ^ (h1 << 3)) ^ (h2 << 16),
                        Self::bytes(t, val ^ (h1 << 9)) ^ (h2 << 5),
                    )
                }
                _ => (addr, val),
            };
        }
        let command = addr & 0xfe00_0000;
        let key = (addr >> 25) & 7;
        if (0x3000_0000..=0x6fff_ffff).contains(&command) {
            self.line_two = true;
            self.xkey = key;
        }
        if command >> 28 == 7 {
            return (addr, val);
        }
        match key {
            1 => {
                let t = &self.dec[K1];
                let tmp = (addr & 0x01ff_ffff) ^ (h1 << 8);
                let mut mask = 0u32;
                for (i, &to) in t.iter().enumerate().take(SIZES[K1]) {
                    mask |= ((tmp >> i) & 1) << to;
                }
                (((mask ^ h2) | command) & DECRYPT_MASK, val)
            }
            2 => {
                let a = (addr & 0x01ff_ffff) ^ (h1 << 1);
                let (hi, lo) = Self::spread(&self.dec[K2], SIZES[K2], a, val ^ (h1 << 16));
                (((hi ^ (h2 << 8)) | command) & DECRYPT_MASK, lo ^ h2)
            }
            3 => {
                let t = &self.dec[K34];
                let tmp = addr ^ (h1 << 8);
                let a = ((u32::from(t[get_byte(tmp, 1)]) << 8)
                    | u32::from(t[get_byte(tmp, 2)])
                    | (tmp & 0xffff_0000))
                    ^ (h2 << 4);
                (a & DECRYPT_MASK, val)
            }
            4 => {
                let t = &self.dec[K34];
                let tmp = addr ^ (h1 << 8);
                let a = ((u32::from(t[get_byte(tmp, 2)]) << 8)
                    | u32::from(t[get_byte(tmp, 1)])
                    | (tmp & 0xffff_0000))
                    ^ (h2 << 4);
                (
                    a & DECRYPT_MASK,
                    Self::bytes(t, val ^ (h1 << 9)) ^ (h2 << 5),
                )
            }
            7 => {
                self.update(addr);
                (addr, val)
            }
            _ => (addr, val),
        }
    }

    /// Encrypts with the given key (1-7), or the key in the code's bits 25-27 when it is another.
    pub fn encrypt(&mut self, addr: u32, val: u32, key: u32) -> (u32, u32) {
        let (h1, h2) = (HSEEDS[1], HSEEDS[2]);
        let command = addr & 0xfe00_0000;
        let key = if key > 0 && key < 8 {
            key
        } else {
            (addr >> 25) & 7
        };
        if self.line_two {
            self.line_two = false;
            return match self.xkey {
                1 | 2 => {
                    let (hi, lo) =
                        Self::spread(&self.enc[X1], SIZES[X1], addr ^ (h2 << 3), val ^ h2);
                    (hi ^ (h1 << 2), lo ^ (h1 << 13))
                }
                3 | 4 => {
                    let t = &self.enc[K34];
                    (
                        Self::bytes(t, addr ^ (h2 << 16)) ^ (h1 << 3),
                        Self::bytes(t, val ^ (h2 << 5)) ^ (h1 << 9),
                    )
                }
                _ => (addr, val),
            };
        }
        if (0x3000_0000..=0x6fff_ffff).contains(&command) {
            self.line_two = true;
            self.xkey = key;
        }
        let (mut a, mut v) = (addr, val);
        match key {
            1 => {
                let t = &self.enc[K1];
                let tmp = (addr & 0x01ff_ffff) ^ h2;
                let mut mask = 0u32;
                for (i, &to) in t.iter().enumerate().take(SIZES[K1]) {
                    mask |= ((tmp >> i) & 1) << to;
                }
                a = (mask ^ (h1 << 8)) | command;
            }
            2 => {
                let (hi, lo) = Self::spread(
                    &self.enc[K2],
                    SIZES[K2],
                    (addr ^ (h2 << 8)) & 0x01ff_ffff,
                    val ^ h2,
                );
                a = (hi ^ (h1 << 1)) | command;
                v = lo ^ (h1 << 16);
            }
            3 => {
                let t = &self.enc[K34];
                let tmp = (addr & 0xf1ff_ffff) ^ (h2 << 4);
                a = ((u32::from(t[get_byte(tmp, 1)]) << 8)
                    | u32::from(t[get_byte(tmp, 2)])
                    | (tmp & 0xffff_0000))
                    ^ (h1 << 8);
            }
            4 => {
                let t = &self.enc[K34];
                let tmp = (addr & 0xf1ff_ffff) ^ (h2 << 4);
                a = ((u32::from(t[get_byte(tmp, 2)]) << 8)
                    | u32::from(t[get_byte(tmp, 1)])
                    | (tmp & 0xffff_0000))
                    ^ (h1 << 8);
                v = Self::bytes(t, val ^ (h2 << 5)) ^ (h1 << 9);
            }
            7 => self.update(addr),
            _ => {}
        }
        (a | (key << 25), v)
    }

    /// Decrypts a cheat's words in place; "7" verifier lines (not second lines) are removed.
    pub fn batch_decrypt(&mut self, code: &mut Vec<u32>) {
        let mut i = 0;
        while i + 1 < code.len() {
            if code[i] >> 28 == 7 && !self.line_two {
                code.drain(i..i + 2);
                continue;
            }
            (code[i], code[i + 1]) = self.decrypt(code[i], code[i + 1]);
            i += 2;
        }
    }

    pub fn batch_encrypt(&mut self, code: &mut [u32], key: u32) {
        for pair in code.as_chunks_mut::<2>().0 {
            (pair[0], pair[1]) = self.encrypt(pair[0], pair[1], key);
        }
    }
}

/// GameShark v5: a "76" line with the CRC of the encrypted lines, first.
pub fn add_verifier(code: &mut Vec<u32>) {
    let line = 0x7600_0000 | (crc(code) << 4);
    code.splice(0..0, [line, 0]);
}

impl Default for Gs3 {
    fn default() -> Self {
        Self::new()
    }
}
