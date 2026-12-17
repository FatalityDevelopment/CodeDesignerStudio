//! Function signatures, the logic: a function's instructions with the parts that change from game to game masked
//! out (jump targets, `lui` halves and the offsets paired with them, `gp`-relative offsets), so the same library
//! function is recognised in another game, wherever it was linked. Signatures are made from a game whose functions
//! are named (an ELF with symbols, or your own labels), saved as a set, and searched for in other games.

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub words: Vec<u32>,
    pub masks: Vec<u32>,
}

/// A set of signatures, as saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignatureSet {
    pub name: String,
    /// Where they were made (the game's serial).
    pub from: String,
    pub signatures: Vec<Signature>,
}

/// Functions shorter than this say too little to be told apart.
pub const MIN_WORDS: usize = 6;
/// The most of a function a signature keeps.
pub const MAX_WORDS: usize = 64;
const JR_RA: u32 = 0x03e0_0008;
const GP: u32 = 28;

fn op(w: u32) -> u32 {
    w >> 26
}
fn rs(w: u32) -> u32 {
    (w >> 21) & 31
}
fn rt(w: u32) -> u32 {
    (w >> 16) & 31
}

/// I-type instructions whose immediate is an address part when its base came from `lui` (or is `gp`).
fn takes_address_offset(o: u32) -> bool {
    matches!(o, 0x08 | 0x09 | 0x0d | 0x14..=0x17 | 0x1a..=0x1f | 0x20..=0x2f | 0x31 | 0x35 | 0x36 | 0x37 | 0x39 | 0x3d | 0x3e | 0x3f)
}

/// The instructions of a function from its start: up to `jr ra` and its delay slot, or `size` bytes when known.
pub fn function_words(words: &[u32], size: Option<u32>) -> &[u32] {
    let limit = size
        .map(|s| (s / 4) as usize)
        .unwrap_or(MAX_WORDS)
        .min(words.len());
    let end = words[..limit]
        .iter()
        .position(|w| *w == JR_RA)
        .map(|i| (i + 2).min(limit))
        .unwrap_or(limit);
    &words[..end]
}

/// A function's words as a signature: jump targets, `lui` immediates and the offsets based on them masked.
pub fn make(name: &str, words: &[u32]) -> Option<Signature> {
    let words: Vec<u32> = words.iter().copied().take(MAX_WORDS).collect();
    if words.len() < MIN_WORDS {
        return None;
    }
    let mut lui = [false; 32];
    let masks = words
        .iter()
        .map(|&w| {
            let o = op(w);
            let mask = match o {
                2 | 3 => 0xfc00_0000,
                0x0f => 0xffff_0000,
                _ if takes_address_offset(o) && (lui[rs(w) as usize] || rs(w) == GP) => 0xffff_0000,
                _ => 0xffff_ffff,
            };
            // What a register holds after this instruction: an address half when lui wrote it.
            if o == 0x0f {
                lui[rt(w) as usize] = true;
            } else if (0x08..=0x0e).contains(&o)
                || (0x20..=0x27).contains(&o)
                || o == 0x1e
                || o == 0x37
            {
                // Writes rt: keeps the address when it adds to the lui half (addiu t0, t0, lo).
                let keeps = matches!(o, 0x09 | 0x0d) && rs(w) == rt(w) && lui[rs(w) as usize];
                lui[rt(w) as usize] = keeps;
            } else if o == 0 {
                lui[((w >> 11) & 31) as usize] = false;
            }
            mask
        })
        .collect::<Vec<u32>>();
    // A signature that is mostly masked matches anywhere.
    let fixed = masks.iter().filter(|m| **m == 0xffff_ffff).count();
    (fixed > MIN_WORDS / 2).then(|| Signature {
        name: name.to_owned(),
        words: words.iter().zip(&masks).map(|(w, m)| w & m).collect(),
        masks,
    })
}

/// A word worth anchoring a search on: whole, and not one every function has.
fn anchor(s: &Signature) -> Option<usize> {
    let common = |w: u32| {
        w == 0
            || w == JR_RA
            || (w >> 16) == 0x27bd
            || (w >> 16) == 0xffbf
            || (w >> 16) == 0xdfbf
            || (w >> 16) == 0x7fbf
            || (w >> 16) == 0x7bbf
            || (w >> 16) == 0xafbf
            || (w >> 16) == 0x8fbf
    };
    s.masks
        .iter()
        .zip(&s.words)
        .position(|(m, w)| *m == 0xffff_ffff && !common(*w))
}

/// Where a signature matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub address: u32,
    pub name: String,
    /// How many places it matched: only a single match names a function.
    pub places: usize,
}

/// Searches `data` (memory from `base`) for the signatures; each found once is a match, the rest are counted.
pub fn find(signatures: &[Signature], base: u32, data: &[u8]) -> Vec<Match> {
    use std::collections::HashMap;
    let words: Vec<u32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let mut by_anchor: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
    for (i, s) in signatures.iter().enumerate() {
        if let Some(k) = anchor(s) {
            by_anchor.entry(s.words[k]).or_default().push((i, k));
        }
    }
    let mut hits: Vec<Vec<u32>> = vec![Vec::new(); signatures.len()];
    for (p, w) in words.iter().enumerate() {
        let Some(candidates) = by_anchor.get(w) else {
            continue;
        };
        for &(i, k) in candidates {
            let Some(start) = p.checked_sub(k) else {
                continue;
            };
            let s = &signatures[i];
            let Some(window) = words.get(start..start + s.words.len()) else {
                continue;
            };
            if window
                .iter()
                .zip(&s.masks)
                .zip(&s.words)
                .all(|((w, m), x)| w & m == *x)
            {
                hits[i].push(base + (start as u32) * 4);
            }
        }
    }
    let mut out: Vec<Match> = hits
        .into_iter()
        .enumerate()
        .filter(|(_, h)| !h.is_empty())
        .map(|(i, h)| Match {
            address: h[0],
            name: signatures[i].name.clone(),
            places: h.len(),
        })
        .collect();
    out.sort_by_key(|m| m.address);
    out
}

fn hex_list(words: &[u32]) -> String {
    words
        .iter()
        .map(|w| format!("{w:08X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_hex_list(text: &str) -> Option<Vec<u32>> {
    text.split_whitespace()
        .map(|w| u32::from_str_radix(w, 16).ok())
        .collect()
}

pub fn serialize(set: &SignatureSet) -> String {
    let signatures: Vec<Value> = set
        .signatures
        .iter()
        .map(
            |s| json!({ "name": s.name, "words": hex_list(&s.words), "masks": hex_list(&s.masks) }),
        )
        .collect();
    serde_json::to_string_pretty(
        &json!({ "name": set.name, "from": set.from, "signatures": signatures }),
    )
    .unwrap_or_default()
}

pub fn parse(text: &str) -> Result<SignatureSet, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = v
        .get("signatures")
        .and_then(Value::as_array)
        .ok_or("No \"signatures\" list.")?;
    let mut signatures = Vec::new();
    for s in list {
        let name = s
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let words = s
            .get("words")
            .and_then(Value::as_str)
            .and_then(parse_hex_list);
        let masks = s
            .get("masks")
            .and_then(Value::as_str)
            .and_then(parse_hex_list);
        match (words, masks) {
            (Some(words), Some(masks))
                if !name.is_empty() && words.len() == masks.len() && !words.is_empty() =>
            {
                signatures.push(Signature { name, words, masks })
            }
            _ => return Err(format!("The signature \"{name}\" is not complete.")),
        }
    }
    Ok(SignatureSet {
        name: v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        from: v
            .get("from")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        signatures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small function: a frame, a call, a global read through lui/lw, a gp read, and the return.
    fn function(target: u32, global_hi: u32, global_lo: u32, gp_offset: u32) -> Vec<u32> {
        vec![
            0x27bd_fff0,                 // addiu sp, sp, -16
            0xafbf_0000,                 // sw ra, 0(sp)
            0x0080_2821,                 // addu a1, a0, zero
            0x0c00_0000 | (target >> 2), // jal target
            0x2404_0003,                 // addiu a0, zero, 3
            0x3c08_0000 | global_hi,     // lui t0, hi
            0x8d02_0000 | global_lo,     // lw v0, lo(t0)
            0x8f83_0000 | gp_offset,     // lw v1, off(gp)
            0x0043_1021,                 // addu v0, v0, v1
            0x8fbf_0000,                 // lw ra, 0(sp)
            JR_RA,
            0x27bd_0010, // addiu sp, sp, 16
            0x2402_0001, // after the function
        ]
    }

    #[test]
    fn masks_what_moves_between_games() {
        let words = function(0x0010_0000, 0x0012, 0x3450, 0x8010);
        let body = function_words(&words, None);
        assert_eq!(body.len(), 12);
        let s = make("Sum", body).unwrap();
        assert_eq!(s.masks[3], 0xfc00_0000);
        assert_eq!(s.masks[5], 0xffff_0000);
        assert_eq!(s.masks[6], 0xffff_0000);
        assert_eq!(s.masks[7], 0xffff_0000);
        assert_eq!(s.masks[4], 0xffff_ffff);
        assert!(make("Tiny", &body[..4]).is_none());
    }

    #[test]
    fn finds_a_function_linked_elsewhere() {
        let s = make(
            "Sum",
            function_words(&function(0x0010_0000, 0x0012, 0x3450, 0x8010), None),
        )
        .unwrap();
        // Another game: the function at another place, calling another address, reading other globals.
        let mut memory = vec![0x2402_0001u32; 64];
        let other = function(0x0020_0040, 0x0030, 0x0010, 0x8200);
        memory.splice(20..20 + other.len(), other);
        let data: Vec<u8> = memory.iter().flat_map(|w| w.to_le_bytes()).collect();
        let found = find(std::slice::from_ref(&s), 0x0010_0000, &data);
        assert_eq!(
            found,
            vec![Match {
                address: 0x0010_0050,
                name: "Sum".into(),
                places: 1
            }]
        );

        let set = SignatureSet {
            name: "libc".into(),
            from: "SCUS-97275".into(),
            signatures: vec![s],
        };
        assert_eq!(parse(&serialize(&set)).unwrap(), set);
        assert!(
            parse("{\"signatures\": [{\"name\": \"x\", \"words\": \"0\", \"masks\": \"\"}]}")
                .is_err()
        );
    }
}
