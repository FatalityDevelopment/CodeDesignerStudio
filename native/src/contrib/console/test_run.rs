//! Code test runs, the logic: what a test sets before it runs (`a0 = 5`, `[000A0000] = 7`), what it expects after
//! (`v0 == 12`, `[000A0000] != 0`), the script the code runs as, and how a run is judged. Values are 32-bit words;
//! registers are set sign-extended, as the CPU holds a 32-bit value, and compared on their low 32 bits.

use super::hooks;

/// The registers a test can set and check: the general-purpose ones.
pub const GPRS: [&str; 31] = [
    "at", "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7", "s0",
    "s1", "s2", "s3", "s4", "s5", "s6", "s7", "t8", "t9", "k0", "k1", "gp", "sp", "fp", "ra",
];

/// A register or a word of memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Register(String),
    Word(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub place: Place,
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub place: Place,
    pub op: Op,
    pub value: u32,
    /// The line as typed, for the report.
    pub text: String,
}

/// `5`, `-1`, `$1F`, `0x1F`: a 32-bit word.
pub fn parse_value(text: &str) -> Option<u32> {
    let t = text.trim().replace('_', "");
    if let Some(hex) = t.strip_prefix('$').or_else(|| t.strip_prefix("0x")) {
        return u32::from_str_radix(hex, 16).ok();
    }
    if let Some(neg) = t.strip_prefix('-') {
        let n: i64 = neg.parse().ok()?;
        return (n <= 0x8000_0000).then(|| (-n) as i32 as u32);
    }
    t.parse::<u32>().ok()
}

fn parse_place(text: &str) -> Result<Place, String> {
    let t = text.trim();
    if let Some(inner) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        let a = hooks::parse_address(inner).ok_or(format!("\"{inner}\" is not an address"))?;
        if !a.is_multiple_of(4) {
            return Err(format!("[{a:08X}] is not a word's address"));
        }
        return Ok(Place::Word(a));
    }
    let r = t.trim_start_matches('$').to_ascii_lowercase();
    if GPRS.contains(&r.as_str()) {
        Ok(Place::Register(r))
    } else {
        Err(format!(
            "\"{t}\" is not a register (v0, a0, t0…) or a word ([000A0000])"
        ))
    }
}

/// Lines without the comments (`#` or `//`) and blanks, with their 1-based numbers.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().enumerate().filter_map(|(i, l)| {
        let l = l.split("//").next().unwrap_or("");
        let l = l.split('#').next().unwrap_or("").trim();
        (!l.is_empty()).then_some((i + 1, l))
    })
}

/// `a0 = 5` lines.
pub fn parse_setup(text: &str) -> Result<Vec<Setting>, String> {
    lines(text)
        .map(|(n, l)| {
            let (place, value) = l.split_once('=').ok_or(format!(
                "Before, line {n}: write it as a0 = 5 or [000A0000] = 7"
            ))?;
            Ok(Setting {
                place: parse_place(place).map_err(|e| format!("Before, line {n}: {e}"))?,
                value: parse_value(value).ok_or(format!(
                    "Before, line {n}: \"{}\" is not a number",
                    value.trim()
                ))?,
            })
        })
        .collect()
}

/// `v0 == 12`, `[000A0000] != 0` lines.
pub fn parse_checks(text: &str) -> Result<Vec<Check>, String> {
    lines(text)
        .map(|(n, l)| {
            let (place, op, value) = if let Some((p, v)) = l.split_once("==") {
                (p, Op::Eq, v)
            } else if let Some((p, v)) = l.split_once("!=") {
                (p, Op::Ne, v)
            } else {
                return Err(format!(
                    "Expect, line {n}: write it as v0 == 12 or [000A0000] != 0"
                ));
            };
            Ok(Check {
                place: parse_place(place).map_err(|e| format!("Expect, line {n}: {e}"))?,
                op,
                value: parse_value(value).ok_or(format!(
                    "Expect, line {n}: \"{}\" is not a number",
                    value.trim()
                ))?,
                text: l.to_owned(),
            })
        })
        .collect()
}

/// The script a test runs: the code at `at`, then a `nop` where the run stops. `ra` is set to that `nop`, so code
/// written as a function (ending `jr ra`) stops there too.
pub fn script(at: u32, body: &str) -> String {
    format!("address ${at:08X}\n{}\nnop\n", body.trim_end())
}

/// Where the run stops: the last word the codes write (the `nop`).
pub fn end_of(codes: &[(u32, u32)]) -> Option<u32> {
    codes
        .iter()
        .filter(|(c, _)| c >> 28 == 2)
        .map(|(c, _)| c & 0x01ff_ffff)
        .max()
}

/// A word sign-extended to the 64 bits a register holds.
pub fn register_value(word: u32) -> u64 {
    word as i32 as i64 as u64
}

/// How a check came out: the value found, and whether it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub check: Check,
    pub found: u32,
    pub passed: bool,
}

pub fn judge(check: &Check, found: u32) -> Outcome {
    let passed = match check.op {
        Op::Eq => found == check.value,
        Op::Ne => found != check.value,
    };
    Outcome {
        check: check.clone(),
        found,
        passed,
    }
}

/// The registers whose low 32 bits differ, before to after, in GPR order.
pub fn changed(before: &[(String, u32)], after: &[(String, u32)]) -> Vec<(String, u32, u32)> {
    GPRS.iter()
        .filter_map(|r| {
            let b = before.iter().find(|(n, _)| n == r)?.1;
            let a = after.iter().find(|(n, _)| n == r)?.1;
            (a != b).then(|| ((*r).to_owned(), b, a))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_as_words() {
        assert_eq!(parse_value("12"), Some(12));
        assert_eq!(parse_value("$1F"), Some(0x1f));
        assert_eq!(parse_value("0x8000_0000"), Some(0x8000_0000));
        assert_eq!(parse_value("-1"), Some(0xffff_ffff));
        assert_eq!(parse_value("-2147483648"), Some(0x8000_0000));
        assert_eq!(parse_value("ten"), None);
        assert_eq!(register_value(0xffff_fffe), 0xffff_ffff_ffff_fffe);
        assert_eq!(register_value(5), 5);
    }

    #[test]
    fn reads_what_a_test_sets_and_expects() {
        let setup =
            parse_setup("# the inputs\na0 = 5\n$A1 = $10 // hex\n[000A0000] = -1\n").unwrap();
        assert_eq!(
            setup,
            vec![
                Setting {
                    place: Place::Register("a0".into()),
                    value: 5
                },
                Setting {
                    place: Place::Register("a1".into()),
                    value: 0x10
                },
                Setting {
                    place: Place::Word(0xa0000),
                    value: 0xffff_ffff
                },
            ]
        );
        let checks = parse_checks("v0 == 21\n[000A0000] != 0").unwrap();
        assert_eq!(checks[0].op, Op::Eq);
        assert_eq!(checks[1].place, Place::Word(0xa0000));
        assert!(judge(&checks[0], 21).passed);
        assert!(!judge(&checks[1], 0).passed);
        assert_eq!(
            parse_setup("pc = 4").unwrap_err(),
            "Before, line 1: \"pc\" is not a register (v0, a0, t0…) or a word ([000A0000])"
        );
        assert_eq!(
            parse_checks("v0 > 3").unwrap_err(),
            "Expect, line 1: write it as v0 == 12 or [000A0000] != 0"
        );
        assert!(parse_setup("[000A0002] = 1").is_err());
    }

    #[test]
    fn stops_after_the_code() {
        assert_eq!(
            script(0xf0000, "  addu v0, a0, a1\n"),
            "address $000F0000\n  addu v0, a0, a1\nnop\n"
        );
        assert_eq!(
            end_of(&[(0x200f_0000, 0x0085_1021), (0x200f_0004, 0)]),
            Some(0xf0004)
        );
        let before = vec![("v0".to_owned(), 1), ("a0".to_owned(), 5)];
        let after = vec![("v0".to_owned(), 21), ("a0".to_owned(), 5)];
        assert_eq!(changed(&before, &after), vec![("v0".to_owned(), 1, 21)]);
    }
}
