//! Conflict check: which ticked cheats write the same memory. PS2 raw codes are read for the bytes they write (the
//! 0/1/2 writes, 3 increments, 4 serial writes, 5 copies, 7 bit operations); pointer writes (6) land where the
//! pointer leads at run time, so they are counted apart. Conditionals write nothing themselves.

use super::cheats::Code;

/// Bytes a cheat writes: `start` and how many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub len: u32,
}

impl Span {
    fn end(&self) -> u32 {
        self.start.saturating_add(self.len)
    }

    fn overlap(&self, other: &Span) -> Option<u32> {
        let start = self.start.max(other.start);
        (start < self.end().min(other.end())).then_some(start)
    }
}

/// What a cheat's codes write: the spans, and how many pointer writes (whose target is not known until they run).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Writes {
    pub spans: Vec<Span>,
    pub pointers: usize,
}

/// The memory PS2 raw codes write, at the address `mask` keeps (EE RAM's offset).
pub fn writes(codes: &[Code], mask: u32) -> Writes {
    let mut out = Writes::default();
    let mut i = 0;
    let at = |a: u32| a & mask;
    while i < codes.len() {
        let c = codes[i];
        let next = codes.get(i + 1).copied();
        let mut used = 1;
        match c.code >> 28 {
            0 => out.spans.push(Span {
                start: at(c.code),
                len: 1,
            }),
            1 => out.spans.push(Span {
                start: at(c.code),
                len: 2,
            }),
            2 => out.spans.push(Span {
                start: at(c.code),
                len: 4,
            }),
            3 => {
                // 300t0vvv aaaaaaaa: t 0/1 bytes, 2/3 halves, 4/5 words (with the amount on the next line).
                let kind = (c.code >> 20) & 0xf;
                let len = match kind {
                    0 | 1 => 1,
                    2 | 3 => 2,
                    _ => 4,
                };
                if kind >= 4 {
                    used = 2;
                }
                out.spans.push(Span {
                    start: at(c.value),
                    len,
                });
            }
            4 => {
                // 4aaaaaaa nnnnssss / vvvvvvvv iiiiiiii: n words, s words apart.
                let count = c.value >> 16;
                let step = (c.value & 0xffff) * 4;
                for k in 0..count.min(0x1_0000) {
                    out.spans.push(Span {
                        start: at(c.code).wrapping_add(k.wrapping_mul(step)),
                        len: 4,
                    });
                }
                used = 2;
            }
            5 => {
                // 5aaaaaaa nnnnnnnn / 0bbbbbbb 00000000: n bytes copied to b.
                if let Some(n) = next {
                    out.spans.push(Span {
                        start: at(n.code),
                        len: c.value,
                    });
                }
                used = 2;
            }
            6 => {
                // 6aaaaaaa vvvvvvvv / 000tnnnn iiiiiiii, then n-1 more offsets two to a line.
                out.pointers += 1;
                let levels = next.map(|n| n.code & 0xffff).unwrap_or(1).max(1);
                used = 2 + (levels as usize - 1).div_ceil(2);
            }
            7 => {
                let len = if (c.value >> 20) & 1 == 0 { 1 } else { 2 };
                out.spans.push(Span {
                    start: at(c.code),
                    len,
                });
            }
            _ => {}
        }
        i += used;
    }
    out
}

/// Two cheats writing the same memory: their names, the first byte both write, and how many places they meet.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub first: String,
    pub second: String,
    pub address: u32,
    pub places: usize,
}

/// The pairs of cheats whose writes meet, in list order.
pub fn find(cheats: &[(String, Writes)]) -> Vec<Conflict> {
    let mut found = Vec::new();
    for (i, (a_name, a)) in cheats.iter().enumerate() {
        for (b_name, b) in &cheats[i + 1..] {
            let mut meets = a
                .spans
                .iter()
                .flat_map(|x| b.spans.iter().filter_map(|y| x.overlap(y)))
                .collect::<Vec<_>>();
            if meets.is_empty() {
                continue;
            }
            meets.sort_unstable();
            meets.dedup();
            found.push(Conflict {
                first: a_name.clone(),
                second: b_name.clone(),
                address: meets[0],
                places: meets.len(),
            });
        }
    }
    found
}

/// The check as one line for the Cheat Manager.
pub fn summary(conflicts: &[Conflict], pointers: usize, cheats: usize) -> String {
    let pointer_note = match pointers {
        0 => String::new(),
        n => format!(
            " {} {} through pointers, which are not known until the game runs.",
            super::cheats::plural(n, "cheat"),
            if n == 1 { "writes" } else { "write" }
        ),
    };
    match conflicts {
        [] => format!(
            "No two of the {} ticked write the same memory.{pointer_note}",
            super::cheats::plural(cheats, "cheat")
        ),
        [c] => format!(
            "\"{}\" and \"{}\" both write {:08X}{}.{pointer_note}",
            c.first,
            c.second,
            c.address,
            if c.places > 1 {
                format!(" ({} places)", c.places)
            } else {
                String::new()
            }
        ),
        [c, rest @ ..] => format!(
            "{} pairs of cheats write the same memory: \"{}\" and \"{}\" at {:08X}, and {} more.{pointer_note}",
            conflicts.len(),
            c.first,
            c.second,
            c.address,
            rest.len()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(code: u32, value: u32) -> Code {
        Code { code, value }
    }

    #[test]
    fn reads_what_each_code_writes() {
        let w = writes(
            &[
                code(0x2012_3450, 1),
                code(0x0012_3460, 1),
                code(0x3040_0000, 0x0012_3470),
                code(0x0000_0005, 0),
                code(0x4012_3480, 0x0003_0002),
                code(0x0000_0001, 0),
                code(0x5012_3500, 0x10),
                code(0x0012_3600, 0),
                code(0x6012_3700, 9),
                code(0x0002_0003, 0x10),
                code(0x0000_0020, 0),
                code(0xD012_3456, 0x0000_0001),
                code(0x7012_3800, 0x0010_00ff),
            ],
            0x01ff_ffff,
        );
        assert_eq!(
            w.spans,
            vec![
                Span {
                    start: 0x123450,
                    len: 4
                },
                Span {
                    start: 0x123460,
                    len: 1
                },
                Span {
                    start: 0x123470,
                    len: 4
                },
                Span {
                    start: 0x123480,
                    len: 4
                },
                Span {
                    start: 0x123488,
                    len: 4
                },
                Span {
                    start: 0x123490,
                    len: 4
                },
                Span {
                    start: 0x123600,
                    len: 0x10
                },
                Span {
                    start: 0x123800,
                    len: 2
                },
            ]
        );
        assert_eq!(w.pointers, 1);
    }

    #[test]
    fn finds_cheats_writing_the_same_memory() {
        let health = writes(&[code(0x2012_3450, 999)], 0x01ff_ffff);
        let god = writes(&[code(0x1012_3452, 1), code(0x2020_0000, 1)], 0x01ff_ffff);
        let ammo = writes(&[code(0x2030_0000, 50)], 0x01ff_ffff);
        let found = find(&[
            ("Health".into(), health),
            ("God Mode".into(), god),
            ("Ammo".into(), ammo),
        ]);
        assert_eq!(
            found,
            vec![Conflict {
                first: "Health".into(),
                second: "God Mode".into(),
                address: 0x123452,
                places: 1,
            }]
        );
        assert_eq!(
            summary(&found, 0, 3),
            "\"Health\" and \"God Mode\" both write 00123452."
        );
        assert_eq!(
            summary(&[], 1, 3),
            "No two of the 3 cheats ticked write the same memory. 1 cheat writes through pointers, which are not known until the game runs."
        );
    }
}
