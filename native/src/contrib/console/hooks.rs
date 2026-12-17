//! Hooks, as the Hook Wizard writes them: the game's code jumps to yours, which runs in free memory (a cave) and
//! returns to the game. What the hook can be depends on the instruction it replaces:
//!
//! - a call (`jal f`) becomes `jal cave`; your code runs, then goes on to `f` (the return address is the game's).
//! - a return (`jr ra`) becomes `j cave`; its delay slot runs as before, then your code, then the return.
//! - anything else that does not change the flow becomes `j cave` and `nop`, the two instructions moved into the
//!   cave (before or after your code), which then jumps back past them.
//!
//! The result is a Code Designer Script: the cave first, then the jump, so the cheat engine never writes the jump
//! before the code it leads to.

/// EE RAM addresses as codes name them.
pub const EE_MASK: u32 = 0x01ff_ffff;
/// `jr ra`.
const JR_RA: u32 = 0x03e0_0008;
/// The registers saved around your code: everything a call may change (v0-v1, a0-a3, t0-t9) and ra.
pub const SAVED: [&str; 17] = [
    "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8", "t9",
    "ra",
];

/// What the hook replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A `jal` to `target`.
    Call { target: u32 },
    /// A `jr ra`.
    Return,
    /// Two ordinary instructions.
    Instruction,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Call { .. } => "Call hook",
            Kind::Return => "Return hook",
            Kind::Instruction => "Instruction hook",
        }
    }

    /// Words of the game's code the hook writes over.
    pub fn patched_words(self) -> u32 {
        match self {
            Kind::Instruction => 2,
            _ => 1,
        }
    }
}

/// The instructions around the hook: the one before (to see whether this one is in a delay slot), this one and
/// the next, with the listing's text for each.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Site {
    pub at: u32,
    pub before: u32,
    pub word: u32,
    pub next: u32,
    pub word_text: String,
    pub next_text: String,
}

/// Whether a word changes the flow (a branch, jump, call, return, `syscall`, `break` or `eret`): such a word
/// cannot move into a cave, and the word after it is its delay slot.
pub fn is_control(word: u32) -> bool {
    let op = word >> 26;
    let rs = (word >> 21) & 0x1f;
    let rt = (word >> 16) & 0x1f;
    match op {
        // jr, jalr, syscall, break.
        0 => matches!(word & 0x3f, 0x08 | 0x09 | 0x0c | 0x0d),
        // bltz, bgez and their likely and linking forms.
        1 => matches!(rt, 0x00..=0x03 | 0x10..=0x13),
        // j, jal, beq, bne, blez, bgtz.
        2..=7 => true,
        // bc0 and eret.
        0x10 => rs == 0x08 || word == 0x4200_0018,
        // bc1, bc2.
        0x11 | 0x12 => rs == 0x08,
        // beql, bnel, blezl, bgtzl.
        0x14..=0x17 => true,
        _ => false,
    }
}

/// Where a `jal` at `at` goes.
pub fn jump_target(at: u32, word: u32) -> u32 {
    (at.wrapping_add(4) & 0xf000_0000) | ((word & 0x03ff_ffff) << 2)
}

/// The hook a site can take, or why it cannot take one.
pub fn kind(site: &Site) -> Result<Kind, String> {
    if !site.at.is_multiple_of(4) {
        return Err("A hook goes on an instruction: its address is a multiple of 4.".into());
    }
    if is_control(site.before) {
        return Err(
            "This instruction is the delay slot of the branch before it. Hook the branch itself (when it is a jal or jr ra), or an instruction past the slot."
                .into(),
        );
    }
    if site.word >> 26 == 3 {
        return Ok(Kind::Call {
            target: jump_target(site.at, site.word),
        });
    }
    if site.word == JR_RA {
        return Ok(Kind::Return);
    }
    if is_control(site.word) {
        return Err(
            "Only a jal or a jr ra can be hooked among branches and jumps: a branch cannot move. Hook an instruction before or after it."
                .into(),
        );
    }
    if is_control(site.next) {
        return Err(
            "The next instruction is a branch or jump. An instruction hook moves two instructions, so hook one further from it (or the jal or jr ra itself)."
                .into(),
        );
    }
    Ok(Kind::Instruction)
}

/// What the hook does, in a sentence.
pub fn explain(site: &Site, kind: Kind, cave: u32) -> String {
    match kind {
        Kind::Call { target } => format!(
            "The call at {:08X} goes to your code at {cave:08X} instead, which then goes on to {target:08X}, so the game's call still happens.",
            site.at
        ),
        Kind::Return => format!(
            "The return at {:08X} jumps to your code at {cave:08X}, which then returns as the function would have. Its delay slot ({}) still runs first.",
            site.at, site.next_text
        ),
        Kind::Instruction => format!(
            "{:08X} jumps to your code at {cave:08X}. The two instructions there ({}, {}) move into your code, which then jumps back to {:08X}.",
            site.at,
            site.word_text,
            site.next_text,
            site.at.wrapping_add(8)
        ),
    }
}

/// How the cave is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Save the registers a call may change (and ra) before your code, and restore them after it.
    pub save: bool,
    /// For an instruction hook: run the moved instructions before your code (so your code sees what they did).
    pub moved_first: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            save: true,
            moved_first: false,
        }
    }
}

/// The stack space the saved registers take (16 bytes each: the EE's registers are 128 bits).
pub fn frame_size() -> u32 {
    SAVED.len() as u32 * 16
}

fn push(out: &mut String, line: impl AsRef<str>) {
    out.push_str("  ");
    out.push_str(line.as_ref());
    out.push('\n');
}

/// The hook as a Code Designer Script: the cave at `cave` (your code, `body`, with what the hook needs around it),
/// then the jump at the site.
pub fn script(site: &Site, kind: Kind, cave: u32, options: Options, body: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "// {} at ${:08X}, made by the Hook Wizard.\n",
        kind.title(),
        site.at
    ));
    out.push_str(&format!("// Your code runs at ${cave:08X}.\n"));
    out.push_str(&format!("address ${cave:08X}\n"));
    let moved = |out: &mut String| {
        push(
            out,
            format!("hexcode ${:08X}  // moved: {}", site.word, site.word_text),
        );
        push(
            out,
            format!("hexcode ${:08X}  // moved: {}", site.next, site.next_text),
        );
    };
    if kind == Kind::Instruction && options.moved_first {
        moved(&mut out);
    }
    let frame = frame_size();
    if options.save {
        push(&mut out, format!("addiu sp, sp, -${frame:04X}"));
        for (i, r) in SAVED.iter().enumerate() {
            push(&mut out, format!("sq {r}, ${:04X}(sp)", i * 16));
        }
    }
    out.push_str("  // Your code:\n");
    if body.trim().is_empty() {
        out.push_str("  nop\n");
    } else {
        for line in body.trim_end().lines() {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("  // Back to the game:\n");
    if options.save {
        for (i, r) in SAVED.iter().enumerate() {
            push(&mut out, format!("lq {r}, ${:04X}(sp)", i * 16));
        }
        push(&mut out, format!("addiu sp, sp, ${frame:04X}"));
    }
    match kind {
        Kind::Call { target } => {
            push(&mut out, format!("j ${target:08X}"));
            push(&mut out, "nop");
        }
        Kind::Return => {
            push(&mut out, "jr ra");
            push(&mut out, "nop");
        }
        Kind::Instruction => {
            if !options.moved_first {
                moved(&mut out);
            }
            push(&mut out, format!("j ${:08X}", site.at.wrapping_add(8)));
            push(&mut out, "nop");
        }
    }
    out.push_str(&format!("\naddress ${:08X}\n", site.at));
    match kind {
        Kind::Call { .. } => push(
            &mut out,
            format!("jal ${cave:08X}  // was: {}", site.word_text),
        ),
        Kind::Return => push(&mut out, format!("j ${cave:08X}  // was: jr ra")),
        Kind::Instruction => {
            push(
                &mut out,
                format!("j ${cave:08X}  // was: {}", site.word_text),
            );
            push(&mut out, format!("nop  // was: {}", site.next_text));
        }
    }
    out
}

/// The script's line (1-based) holding the jump the hook writes: the first line after its last `address`.
pub fn jump_line(script: &str) -> usize {
    script
        .lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("address "))
        .map(|(i, _)| i + 2)
        .last()
        .unwrap_or(0)
}

/// How many bytes of the compiled codes land in the cave (from `cave` on, outside the words the hook patches).
pub fn cave_bytes(codes: &[(u32, u32)], site: u32, kind: Kind, cave: u32) -> u32 {
    let patched = (site & EE_MASK)..(site & EE_MASK) + 4 * kind.patched_words();
    let start = cave & EE_MASK;
    codes
        .iter()
        .filter(|(code, _)| code >> 28 == 2)
        .map(|(code, _)| code & EE_MASK)
        .filter(|a| *a >= start && !patched.contains(a))
        .map(|a| a + 4 - start)
        .max()
        .unwrap_or(0)
}

/// A run of free memory: where it starts and how many bytes it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreeRun {
    pub address: u32,
    pub length: u32,
}

/// Runs of zero words in `data` (read from `base`) with at least `min` bytes, largest first, at most `limit`. Each
/// starts 16 bytes into its zeros, on a 16-byte boundary, so a zero that ends the data before it is left alone.
pub fn free_runs(base: u32, data: &[u8], min: u32, limit: usize) -> Vec<FreeRun> {
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    let words = data.len() / 4;
    let close = |from: usize, to: usize, runs: &mut Vec<FreeRun>| {
        let first = base as u64 + from as u64 * 4;
        let end = base as u64 + to as u64 * 4;
        let address = (first + 16 + 15) & !15;
        if end > address && end - address >= min as u64 {
            runs.push(FreeRun {
                address: address as u32,
                length: (end - address) as u32,
            });
        }
    };
    for i in 0..words {
        let zero = data[i * 4..i * 4 + 4] == [0, 0, 0, 0];
        match (zero, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                close(s, i, &mut runs);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        close(s, words, &mut runs);
    }
    runs.sort_by(|a, b| b.length.cmp(&a.length).then(a.address.cmp(&b.address)));
    runs.truncate(limit);
    runs
}

/// A hex address typed by hand: `00123450`, `0x00123450` or `$00123450`.
pub fn parse_address(text: &str) -> Option<u32> {
    let t = text.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('$'))
        .unwrap_or(t);
    if t.is_empty() || t.len() > 8 {
        return None;
    }
    u32::from_str_radix(t, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(word: u32, next: u32) -> Site {
        Site {
            at: 0x0012_3450,
            before: 0x2484_0001, // addiu a0, a0, 1
            word,
            next,
            word_text: "w".into(),
            next_text: "n".into(),
        }
    }

    #[test]
    fn tells_control_flow_from_ordinary_instructions() {
        assert!(is_control(0x0c04_0000)); // jal
        assert!(is_control(JR_RA));
        assert!(is_control(0x1040_0003)); // beq v0, zero
        assert!(is_control(0x5040_0003)); // beql
        assert!(is_control(0x0441_0002)); // bgez
        assert!(is_control(0x4501_0002)); // bc1t
        assert!(is_control(0x0000_000c)); // syscall
        assert!(is_control(0x4200_0018)); // eret
        assert!(!is_control(0)); // nop
        assert!(!is_control(0x8c82_0010)); // lw v0, 16(a0)
        assert!(!is_control(0x4482_0000)); // mtc1
        assert!(!is_control(0x7c82_0000)); // sq
    }

    #[test]
    fn picks_the_hook_a_site_can_take() {
        // jal 0x00100000 at 0x00123450.
        assert_eq!(
            kind(&site(0x0c04_0000, 0)),
            Ok(Kind::Call {
                target: 0x0010_0000
            })
        );
        assert_eq!(kind(&site(JR_RA, 0)), Ok(Kind::Return));
        assert_eq!(kind(&site(0x8c82_0010, 0)), Ok(Kind::Instruction));
        // A branch, a branch next, a delay slot, a misaligned address.
        assert!(kind(&site(0x1040_0003, 0)).is_err());
        assert!(kind(&site(0x8c82_0010, JR_RA)).is_err());
        let mut slot = site(0x8c82_0010, 0);
        slot.before = 0x0c04_0000;
        assert!(kind(&slot).is_err());
        let mut odd = site(0, 0);
        odd.at += 2;
        assert!(kind(&odd).is_err());
    }

    #[test]
    fn writes_a_call_hook_with_the_cave_first() {
        let s = site(0x0c04_0000, 0);
        let k = kind(&s).unwrap();
        let text = script(
            &s,
            k,
            0x000f_0000,
            Options {
                save: false,
                moved_first: false,
            },
            "  li v0, 1",
        );
        let cave = text.find("address $000F0000").unwrap();
        let hook = text.find("address $00123450").unwrap();
        assert!(cave < hook);
        assert!(text.contains("  li v0, 1\n  // Back to the game:\n  j $00100000\n  nop\n"));
        assert!(text.contains("jal $000F0000  // was: w"));
        let jump = jump_line(&text);
        assert!(
            text.lines()
                .nth(jump - 1)
                .unwrap()
                .contains("jal $000F0000")
        );
        assert!(!text.contains("sq "));
    }

    #[test]
    fn saves_registers_and_moves_instructions() {
        let s = site(0x8c82_0010, 0x0000_0000);
        let text = script(&s, Kind::Instruction, 0x000f_0000, Options::default(), "");
        assert!(text.contains("  addiu sp, sp, -$0110\n  sq v0, $0000(sp)\n"));
        assert!(text.contains("  lq ra, $0100(sp)\n  addiu sp, sp, $0110\n"));
        // After your code by default: the moved words, then back past them.
        let moved = text.find("hexcode $8C820010").unwrap();
        assert!(moved > text.find("// Back to the game").unwrap());
        assert!(text.contains("  j $00123458\n  nop\n"));
        assert!(text.contains("  j $000F0000  // was: w\n  nop  // was: n\n"));
        let first = script(
            &s,
            Kind::Instruction,
            0x000f_0000,
            Options {
                save: false,
                moved_first: true,
            },
            "",
        );
        assert!(first.find("hexcode $8C820010").unwrap() < first.find("// Your code:").unwrap());
        let ret = script(&s, Kind::Return, 0x000f_0000, Options::default(), "");
        assert!(ret.contains("  jr ra\n  nop\n\naddress $00123450\n  j $000F0000"));
    }

    #[test]
    fn measures_the_cave_from_the_codes() {
        let codes = [
            (0x200f_0000, 0),
            (0x200f_0004, 0),
            (0x200f_0008, 0),
            (0x2012_3450, 0),
        ];
        assert_eq!(
            cave_bytes(&codes, 0x0012_3450, Kind::Call { target: 0 }, 0x000f_0000),
            12
        );
    }

    #[test]
    fn finds_runs_of_zeros() {
        let mut data = vec![1u8; 0x100];
        data[0x10..0xa0].fill(0);
        data[0xc0..0xd0].fill(0);
        let runs = free_runs(0x1000, &data, 0x20, 10);
        // 0x1010..0x10a0 starts 16 bytes in, at 0x1020; the second run is too small.
        assert_eq!(
            runs,
            [FreeRun {
                address: 0x1020,
                length: 0x80
            }]
        );
        let tail = free_runs(0, &[1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0], 0, 5);
        assert!(tail.is_empty());
        assert_eq!(parse_address("$000F0000"), Some(0x000f_0000));
        assert_eq!(parse_address("0x10"), Some(0x10));
        assert_eq!(parse_address("xyz"), None);
    }
}
