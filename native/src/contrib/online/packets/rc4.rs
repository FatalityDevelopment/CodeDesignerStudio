//! The Medius flavour of RC4 that encrypts SCERT records (`web/src/contrib/network/rc4.ts`, Code Designer's
//! PS2_RC4.cs from Horizon's RT.Cryptography): a reversed initial table, the record's 4-byte hash scrambled in before
//! a 64-byte key schedule, and feedback from the plaintext. Each record is decrypted on its own, so any record can be
//! read with the connection's key, and the hash (the first bytes of the plaintext's SHA-1) says whether the key was
//! right.

const STATE: usize = 256;
pub const KEY_LENGTH: usize = 64;

fn schedule(key: &[u8], hash: &[u8; 4]) -> [u8; STATE] {
    let mut s = [0u8; STATE];
    for (i, v) in s.iter_mut().enumerate() {
        *v = (STATE - 1 - i) as u8;
    }
    let (mut li, mut id, mut c) = (0usize, 0usize, 0usize);
    loop {
        let v = hash[id] as usize + li;
        id = (id + 1) & 3;
        let t = s[c];
        li = (t as usize + v) & 0xff;
        s[c] = s[li];
        s[li] = t;
        c = (c + 5) & 0xff;
        if c == 0 {
            break;
        }
    }
    li = 0;
    let mut k = 0usize;
    loop {
        let kb = key[k] as usize + li;
        k = (k + 1) & 0x3f;
        let t = s[c];
        li = (t as usize + kb) & 0xff;
        s[c] = s[li];
        s[li] = t;
        c = (c + 3) & 0xff;
        if c == 0 {
            break;
        }
    }
    s
}

/// Whether a record hash says "encrypted" (zero means the payload is plaintext).
pub fn hash_is_set(hash: &[u8; 4]) -> bool {
    !(hash[0] == 0 && hash[1] == 0 && hash[2] == 0 && hash[3] & 0x1f == 0)
}

/// A record's payload decrypted with a 64-byte key and the record's hash.
pub fn decrypt(key: &[u8], hash: &[u8; 4], data: &[u8]) -> Vec<u8> {
    if key.len() != KEY_LENGTH || !hash_is_set(hash) {
        return data.to_vec();
    }
    let mut s = schedule(key, hash);
    let (mut x, mut y) = (0usize, 0usize);
    data.iter()
        .map(|&d| {
            y = (y + 5) & 0xff;
            let a = s[y];
            x = (a as usize + x) & 0xff;
            s[y] = s[x];
            s[x] = a;
            let p = d ^ s[(s[y] as usize + a as usize) & 0xff];
            x = (s[p as usize] as usize + x) & 0xff;
            p
        })
        .collect()
}

/// A payload encrypted with a 64-byte key: the ciphertext and the record hash (cipher context 0-7 in its top bits).
#[cfg(test)]
pub fn encrypt(key: &[u8], context: u8, data: &[u8]) -> (Vec<u8>, [u8; 4]) {
    let hash = record_hash(data, context);
    let mut s = schedule(key, &hash);
    let (mut x, mut y) = (0usize, 0usize);
    let cipher = data
        .iter()
        .map(|&d| {
            x = (x + 5) & 0xff;
            y = (y + s[x] as usize) & 0xff;
            s.swap(x, y);
            let c = d ^ s[(s[x] as usize + s[y] as usize) & 0xff];
            y = (s[d as usize] as usize + y) & 0xff;
            c
        })
        .collect();
    (cipher, hash)
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    sha1_smol::Sha1::from(data).digest().bytes()
}

/// The 4-byte record hash: SHA-1's first bytes, the cipher context in the top 3 bits of the last.
#[cfg(test)]
pub fn record_hash(data: &[u8], context: u8) -> [u8; 4] {
    let h = sha1(data);
    [h[0], h[1], h[2], (h[3] & 0x1f) | ((context & 7) << 5)]
}

/// Whether `plain` is what a record with this hash held (the hash bits the context does not use match).
pub fn hash_matches(plain: &[u8], hash: &[u8; 4]) -> bool {
    let h = sha1(plain);
    h[0] == hash[0] && h[1] == hash[1] && h[2] == hash[2] && h[3] & 0x1f == hash[3] & 0x1f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decrypts_what_it_encrypted_and_checks_the_hash() {
        let key: Vec<u8> = (0..64u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(11))
            .collect();
        let plain = b"\x01\x0bSOCOM II says hello".to_vec();
        let (cipher, hash) = encrypt(&key, 3, &plain);
        assert_ne!(cipher, plain);
        assert_eq!(hash[3] >> 5, 3);
        let back = decrypt(&key, &hash, &cipher);
        assert_eq!(back, plain);
        assert!(hash_matches(&back, &hash));
        let mut wrong = key.clone();
        wrong[0] ^= 1;
        assert!(!hash_matches(&decrypt(&wrong, &hash, &cipher), &hash));
        // SHA-1 as everyone computes it.
        assert_eq!(sha1(b"abc")[..4], [0xa9, 0x99, 0x3e, 0x36],);
    }
}
