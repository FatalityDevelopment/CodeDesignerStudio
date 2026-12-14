//! Joker codes (`web/src/contrib/console/jokerCodes.ts`): a cheat that only applies while a button combination is
//! held, by comparing the game's copy of the pad word with the combination. The pad word has one bit per button, and
//! most games keep it active-low (a pressed button reads 0), some active-high, a few byte-swapped.

/// The PS2 pad buttons in the order combinations are shown: shoulders, d-pad, face buttons, select/start, sticks.
pub const PAD_ORDER: [&str; 16] = [
    "l1", "l2", "r1", "r2", "up", "down", "left", "right", "triangle", "circle", "cross", "square",
    "select", "start", "l3", "r3",
];

/// Each button's bit in the PS2 pad word.
pub fn pad_bit(button: &str) -> Option<u16> {
    Some(match button {
        "select" => 0x0001,
        "l3" => 0x0002,
        "r3" => 0x0004,
        "start" => 0x0008,
        "up" => 0x0010,
        "right" => 0x0020,
        "down" => 0x0040,
        "left" => 0x0080,
        "l2" => 0x0100,
        "r2" => 0x0200,
        "l1" => 0x0400,
        "r1" => 0x0800,
        "triangle" => 0x1000,
        "circle" => 0x2000,
        "cross" => 0x4000,
        "square" => 0x8000,
        _ => return None,
    })
}

pub fn is_pad_button(id: &str) -> bool {
    pad_bit(id).is_some()
}

pub fn label(button: &str) -> &str {
    match button {
        "l1" => "L1",
        "l2" => "L2",
        "r1" => "R1",
        "r2" => "R2",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "triangle" => "Triangle",
        "circle" => "Circle",
        "cross" => "X",
        "square" => "Square",
        "select" => "Select",
        "start" => "Start",
        "l3" => "L3",
        "r3" => "R3",
        other => other,
    }
}

/// How a game stores the pad word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Encoding {
    /// A pressed button reads 1 (else 0, the hardware's way).
    pub high: bool,
    /// The two bytes swapped.
    pub swap: bool,
}

/// The buttons of `buttons` that are pad buttons, in display order.
pub fn sort_combo<'a>(buttons: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let set: Vec<&str> = buttons.into_iter().collect();
    PAD_ORDER
        .iter()
        .filter(|b| set.contains(b))
        .map(|b| (*b).to_owned())
        .collect()
}

pub fn combo_label(buttons: &[String]) -> String {
    if buttons.is_empty() {
        return "nothing".into();
    }
    sort_combo(buttons.iter().map(String::as_str))
        .iter()
        .map(|b| label(b))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The 16-bit value the pad word holds while exactly `buttons` are pressed.
pub fn pad_value(buttons: &[String], enc: Encoding) -> u16 {
    let bits = buttons
        .iter()
        .filter_map(|b| pad_bit(b))
        .fold(0u16, |a, b| a | b);
    let v = if enc.high { bits } else { !bits };
    if enc.swap { v.swap_bytes() } else { v }
}

/// The buttons a pad word value stands for.
pub fn pad_buttons(value: u16, enc: Encoding) -> Vec<String> {
    let v = if enc.swap { value.swap_bytes() } else { value };
    let bits = if enc.high { v } else { !v };
    PAD_ORDER
        .iter()
        .filter(|b| pad_bit(b).is_some_and(|bit| bits & bit != 0))
        .map(|b| (*b).to_owned())
        .collect()
}

/// EE RAM addresses a code can name.
pub const EE_MASK: u32 = 0x01ff_ffff;

/// The activator around `body` (code lines): the compare line alone with no body; a compare before each line for
/// one line or `each`; otherwise one multi-line compare (E) per 255 lines.
pub fn joker_code(address: u32, value: u16, body: &[String], each: bool) -> Vec<String> {
    let at = address & EE_MASK;
    let d = format!("D{at:07X} 0000{value:04X}");
    if body.is_empty() {
        return vec![d];
    }
    if each || body.len() == 1 {
        return body
            .iter()
            .flat_map(|line| [d.clone(), line.clone()])
            .collect();
    }
    let mut out = Vec::new();
    for chunk in body.chunks(0xff) {
        out.push(format!("E0{:02X}{value:04X} 0{at:07X}", chunk.len()));
        out.extend(chunk.iter().cloned());
    }
    out
}

/// `AAAAAAAA VVVVVVVV` lines from text, comments and anything else dropped.
pub fn code_lines(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|raw| {
            let line = ["//", "#", ";"]
                .iter()
                .fold(raw, |l, c| l.split(c).next().unwrap_or(""));
            let mut parts = line.split_whitespace();
            let (a, v) = (parts.next()?, parts.next()?);
            let hex8 = |s: &str| s.len() == 8 && s.chars().all(|c| c.is_ascii_hexdigit());
            (parts.next().is_none() && hex8(a) && hex8(v))
                .then(|| format!("{} {}", a.to_uppercase(), v.to_uppercase()))
        })
        .collect()
}

/// A place the game keeps its pad word, as a joker compares it.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub address: u32,
    pub enc: Encoding,
}

const ENCODINGS: [Encoding; 4] = [
    Encoding {
        high: false,
        swap: false,
    },
    Encoding {
        high: true,
        swap: false,
    },
    Encoding {
        high: false,
        swap: true,
    },
    Encoding {
        high: true,
        swap: true,
    },
];

/// Where the game keeps the pad word, from memory before and while `combo` was held: halfwords that held "nothing
/// pressed" before and the combo after, in any encoding.
pub fn pad_candidates(changes: &[(u64, Vec<u8>, Vec<u8>)], combo: &[String]) -> Vec<Candidate> {
    let wanted: Vec<(Encoding, u16, u16)> = ENCODINGS
        .iter()
        .map(|e| (*e, pad_value(&[], *e), pad_value(combo, *e)))
        .collect();
    let mut out = Vec::new();
    for (address, before, after) in changes {
        let len = before.len().min(after.len());
        let mut k = (address % 2) as usize;
        while k + 1 < len {
            let b = u16::from_le_bytes([before[k], before[k + 1]]);
            let a = u16::from_le_bytes([after[k], after[k + 1]]);
            if let Some((enc, _, _)) = wanted
                .iter()
                .find(|(_, idle, held)| *idle == b && *held == a)
            {
                out.push(Candidate {
                    address: (*address as u32).wrapping_add(k as u32) & EE_MASK,
                    enc: *enc,
                });
            }
            k += 2;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(b: &[&str]) -> Vec<String> {
        b.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn encodes_pad_words() {
        let low = Encoding::default();
        assert_eq!(pad_value(&[], low), 0xffff);
        assert_eq!(pad_value(&combo(&["l1", "r1"]), low), 0xf3ff);
        let high_swapped = Encoding {
            high: true,
            swap: true,
        };
        assert_eq!(pad_value(&combo(&["cross"]), high_swapped), 0x0040);
        assert_eq!(pad_buttons(0xf3ff, low), combo(&["l1", "r1"]));
        assert_eq!(
            combo_label(&combo(&["start", "l1", "cross"])),
            "L1 + X + Start"
        );
        assert_eq!(combo_label(&[]), "nothing");
    }

    #[test]
    fn writes_activators_as_the_web_build() {
        let body = combo(&["20123456 000003E8", "20123458 00000001"]);
        assert_eq!(
            joker_code(0x2012_3456, 0xfbff, &[], false),
            ["D0123456 0000FBFF"]
        );
        assert_eq!(
            joker_code(0x0012_3456, 0xfbff, &body[..1], false),
            ["D0123456 0000FBFF", "20123456 000003E8"]
        );
        assert_eq!(
            joker_code(0x0012_3456, 0xfbff, &body, false),
            [
                "E002FBFF 00123456",
                "20123456 000003E8",
                "20123458 00000001"
            ]
        );
        assert_eq!(joker_code(0x0012_3456, 0xfbff, &body, true).len(), 4);
    }

    #[test]
    fn reads_code_lines() {
        assert_eq!(
            code_lines("// title\n20123456 000003e8 // note\nnot a code\n  2012345A 00000001\n"),
            ["20123456 000003E8", "2012345A 00000001"]
        );
    }

    #[test]
    fn finds_the_pad_word_in_a_diff() {
        let held = combo(&["l1", "r1"]);
        // At 0x1000: idle FFFF then F3FF (active-low), little-endian bytes; at 0x2001 (odd): unrelated bytes.
        let changes = vec![
            (0x0ffeu64, vec![0, 0, 0xff, 0xff], vec![1, 0, 0xff, 0xf3]),
            (0x2001u64, vec![0, 0xff, 0xff], vec![0, 0x12, 0x34]),
        ];
        assert_eq!(
            pad_candidates(&changes, &held),
            [Candidate {
                address: 0x1000,
                enc: Encoding::default()
            }]
        );
    }
}
