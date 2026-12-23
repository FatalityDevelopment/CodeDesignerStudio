//! The colours of code, the same wherever code is shown: the Disassembly, a `.cds` file in the editor, and code in
//! the chat. Registers are coloured by their role in the calling convention (Code Designer's `dis-reg-*`), so `a0`,
//! `r0` or `ecx` has one colour in a listing, in a script and in a reply. Each colour is a setting
//! (`codeColors.*`, Settings › Code Colors); the defaults are Code Designer's Disassembly colours.

use std::cell::Cell;

use gpui_kit::{App, Rgba, rgb};
use serde_json::json;

use super::configuration::{self, Kind, Section, Setting};

/// What a register is for, in its CPU's calling convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// MIPS `zero`.
    Zero,
    /// MIPS `at`, the assembler's.
    Assembler,
    /// Return values and the return address: `v0`, `v1`, `ra`; ARM `lr`; x86 `eax`.
    Return,
    /// Arguments: `a0`-`a3`; ARM `r0`-`r3`.
    Argument,
    /// Free to clobber: `t0`-`t9`; ARM `r12`/`ip`; x86 `ecx`, `edx`.
    Temporary,
    /// Kept across calls, and the stack: `s0`-`s8`, `sp`, `fp`; ARM `r4`-`r11`; x86 `ebx`, `esi`, `edi`, `ebp`, `esp`.
    Saved,
    /// MIPS `k0`, `k1`.
    Kernel,
    /// The rest: `gp`, `hi`, `lo`, floating point and vector units, `pc`, status and segment registers.
    Special,
}

/// What a piece of code is, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Text,
    Mnemonic,
    /// A mnemonic that changes the flow: branches, jumps, calls, returns.
    Branch,
    Register(Role),
    Number,
    Label,
    /// Script directives (`address`, `hook`, `freeze`).
    Keyword,
    Comment,
    String,
    /// Commas, brackets and the like between operands.
    Punctuation,
}

/// Every colour code is drawn in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: Rgba,
    pub mnemonic: Rgba,
    pub branch: Rgba,
    pub zero: Rgba,
    pub assembler: Rgba,
    pub return_: Rgba,
    pub argument: Rgba,
    pub temporary: Rgba,
    pub saved: Rgba,
    pub kernel: Rgba,
    pub special: Rgba,
    pub number: Rgba,
    pub address: Rgba,
    pub label: Rgba,
    pub keyword: Rgba,
    pub comment: Rgba,
    pub string: Rgba,
    pub punctuation: Rgba,
}

/// The settings: key, default, what it colours.
const SETTINGS: [(&str, u32, &str); 18] = [
    (
        "codeColors.text",
        0xd4d4d4,
        "Operands and words that are nothing else.",
    ),
    ("codeColors.mnemonic", 0xe8e8e8, "Instruction names."),
    (
        "codeColors.branch",
        0xdcdcaa,
        "Instructions that change the flow: branches, jumps, calls and returns.",
    ),
    (
        "codeColors.registers.zero",
        0x8b949e,
        "The zero register (MIPS zero).",
    ),
    (
        "codeColors.registers.assembler",
        0xc586c0,
        "The assembler's register (MIPS at).",
    ),
    (
        "codeColors.registers.return",
        0xff6b7a,
        "Return values and the return address: v0, v1, ra; ARM lr; x86 eax.",
    ),
    (
        "codeColors.registers.argument",
        0x9cdcfe,
        "Argument registers: a0-a3; ARM r0-r3.",
    ),
    (
        "codeColors.registers.temporary",
        0xb5cea8,
        "Temporaries: t0-t9; ARM r12 (ip); x86 ecx, edx.",
    ),
    (
        "codeColors.registers.saved",
        0xdcdcaa,
        "Saved registers and the stack: s0-s8, sp, fp; ARM r4-r11; x86 ebx, esi, edi, ebp, esp.",
    ),
    (
        "codeColors.registers.kernel",
        0xf48771,
        "Kernel registers (MIPS k0, k1).",
    ),
    (
        "codeColors.registers.special",
        0x4ec9b0,
        "Other registers: gp, hi, lo, floating point and vector units, pc, status and segment registers.",
    ),
    (
        "codeColors.number",
        0xd7ba7d,
        "Numbers: immediates, offsets, values.",
    ),
    (
        "codeColors.address",
        0x4fc1ff,
        "Addresses: the Disassembly's address column, addresses the chat shows.",
    ),
    (
        "codeColors.label",
        0x4ec9b0,
        "Labels: their definitions and references.",
    ),
    (
        "codeColors.keyword",
        0x569cd6,
        "Script directives (address, hook, freeze, ...).",
    ),
    ("codeColors.comment", 0x6a9955, "Comments."),
    ("codeColors.string", 0xce9178, "Strings."),
    (
        "codeColors.punctuation",
        0x8b949e,
        "Commas, brackets and the like between operands.",
    ),
];

impl Palette {
    /// Code Designer's Disassembly colours.
    pub fn default_colours() -> Self {
        Self::from_lookup(|_| None)
    }

    /// Each colour from `value(key)`, else its default.
    fn from_lookup(value: impl Fn(&str) -> Option<Rgba>) -> Self {
        let get = |i: usize| {
            let (key, default, _) = SETTINGS[i];
            value(key).unwrap_or_else(|| rgb(default))
        };
        Self {
            text: get(0),
            mnemonic: get(1),
            branch: get(2),
            zero: get(3),
            assembler: get(4),
            return_: get(5),
            argument: get(6),
            temporary: get(7),
            saved: get(8),
            kernel: get(9),
            special: get(10),
            number: get(11),
            address: get(12),
            label: get(13),
            keyword: get(14),
            comment: get(15),
            string: get(16),
            punctuation: get(17),
        }
    }

    pub fn get(&self, token: Token) -> Rgba {
        match token {
            Token::Text => self.text,
            Token::Mnemonic => self.mnemonic,
            Token::Branch => self.branch,
            Token::Register(role) => self.role(role),
            Token::Number => self.number,
            Token::Label => self.label,
            Token::Keyword => self.keyword,
            Token::Comment => self.comment,
            Token::String => self.string,
            Token::Punctuation => self.punctuation,
        }
    }

    pub fn role(&self, role: Role) -> Rgba {
        match role {
            Role::Zero => self.zero,
            Role::Assembler => self.assembler,
            Role::Return => self.return_,
            Role::Argument => self.argument,
            Role::Temporary => self.temporary,
            Role::Saved => self.saved,
            Role::Kernel => self.kernel,
            Role::Special => self.special,
        }
    }

    /// A register name's colour, None for a word that is not a register.
    pub fn register(&self, name: &str) -> Option<Rgba> {
        register_role(name).map(|r| self.role(r))
    }
}

/// `#rrggbb` (or `rrggbb`, or `#rgb`) as a colour.
pub fn parse_colour(text: &str) -> Option<Rgba> {
    let hex = text.trim().trim_start_matches('#');
    let value = match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok()?,
        3 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            ((r * 0x11) << 16) | ((g * 0x11) << 8) | (b * 0x11)
        }
        _ => return None,
    };
    Some(rgb(value))
}

/// Whether `n` is one of `prefix` followed by a number up to `max` (`t9`, `r12`, `xmm7`).
fn numbered(name: &str, prefix: &str, max: u32) -> bool {
    name.strip_prefix(prefix)
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| n <= max)
}

/// A register's role, from its name in any of the consoles' CPUs (MIPS, ARM, x86); None for a word that is not
/// a register.
pub fn register_role(name: &str) -> Option<Role> {
    let bare = name.trim_start_matches(['$', '%']).to_ascii_lowercase();
    let b = bare.as_str();
    let role = match b {
        // MIPS.
        "zero" => Role::Zero,
        "at" => Role::Assembler,
        "v0" | "v1" | "ra" => Role::Return,
        "k0" | "k1" => Role::Kernel,
        "gp" | "hi" | "lo" | "hi1" | "lo1" | "sa" | "acc" | "q" | "p" | "i" | "r" => Role::Special,
        _ if numbered(b, "a", 3) => Role::Argument,
        _ if numbered(b, "t", 9) => Role::Temporary,
        _ if numbered(b, "s", 8) || matches!(b, "sp" | "fp") => Role::Saved,
        _ if numbered(b, "f", 31) || numbered(b, "vf", 31) || numbered(b, "vi", 15) => {
            Role::Special
        }
        // ARM.
        _ if numbered(b, "r", 3) => Role::Argument,
        _ if numbered(b, "r", 11) || matches!(b, "sb" | "sl") => Role::Saved,
        "r12" | "ip" => Role::Temporary,
        "r13" => Role::Saved,
        "r14" | "lr" => Role::Return,
        "r15" | "pc" => Role::Special,
        _ if b.starts_with("cpsr") || b.starts_with("spsr") || b.starts_with("apsr") => {
            Role::Special
        }
        // x86.
        "eax" | "ax" | "al" | "ah" | "rax" => Role::Return,
        "ecx" | "cx" | "cl" | "ch" | "edx" | "dx" | "dl" | "dh" => Role::Temporary,
        "ebx" | "bx" | "bl" | "bh" | "esi" | "si" | "edi" | "di" | "ebp" | "bp" | "esp" => {
            Role::Saved
        }
        "eip" | "eflags" | "cs" | "ds" | "es" | "fs" | "gs" | "ss" => Role::Special,
        _ if numbered(b, "st", 7)
            || numbered(b, "mm", 7)
            || numbered(b, "xmm", 7)
            || numbered(b, "cr", 4)
            || numbered(b, "dr", 7) =>
        {
            Role::Special
        }
        // Any other `$name` is a register the listing knows by name (COP0's, the VU's).
        _ if name.starts_with('$') && b.starts_with(|c: char| c.is_ascii_alphabetic()) => {
            Role::Special
        }
        _ => return None,
    };
    Some(role)
}

/// ARM's condition codes, which an instruction may end with (`bne`, `blge`, `addeq`).
pub const ARM_CONDITIONS: [&str; 16] = [
    "eq", "ne", "cs", "hs", "cc", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le",
];

/// Whether a mnemonic changes the flow (a branch, jump, call or return) on this console ("ps2", "nds", "xbox"):
/// the Disassembly learns it from the emulator, a script or a reply from the name.
pub fn is_branch(mnemonic: &str, console: &str) -> bool {
    let m = mnemonic.to_ascii_lowercase();
    let m = m.as_str();
    match console {
        "nds" => ["blx", "bl", "bx", "b"].iter().any(|p| {
            m.strip_prefix(p).is_some_and(|rest| {
                rest.is_empty() || rest == "al" || ARM_CONDITIONS.contains(&rest)
            })
        }),
        "xbox" => {
            m.starts_with('j')
                || m.starts_with("loop")
                || matches!(m, "call" | "ret" | "retn" | "retf" | "iret" | "iretd")
        }
        _ => m.starts_with('j') || (m.starts_with('b') && m != "break") || m == "eret",
    }
}

thread_local! {
    static CURRENT: Cell<Option<Palette>> = const { Cell::new(None) };
}

/// The colours now (the settings', once read; the defaults before).
pub fn current() -> Palette {
    CURRENT
        .with(|c| c.get())
        .unwrap_or_else(Palette::default_colours)
}

fn read(cx: &App) -> Palette {
    Palette::from_lookup(|key| parse_colour(&configuration::get_string(cx, key)))
}

pub fn activate(cx: &mut App) {
    configuration::register(
        cx,
        Section {
            parent: None,
            id: "codeColors",
            title: "Code Colors",
            order: 15,
            settings: SETTINGS
                .iter()
                .enumerate()
                .map(|(i, (key, default, description))| {
                    Setting::new(
                        key,
                        Kind::String,
                        json!(format!("#{default:06x}")),
                        description,
                    )
                    .order(i as i32)
                })
                .collect(),
        },
    );
    CURRENT.with(|c| c.set(Some(read(cx))));
    configuration::on_change(cx, |key, cx| {
        if key.starts_with("codeColors.") {
            CURRENT.with(|c| c.set(Some(read(cx))));
            cx.refresh_windows();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_each_cpus_registers_their_roles() {
        // MIPS, as the Disassembly always coloured them.
        assert_eq!(register_role("a0"), Some(Role::Argument));
        assert_eq!(register_role("$ra"), Some(Role::Return));
        assert_eq!(register_role("t9"), Some(Role::Temporary));
        assert_eq!(register_role("s8"), Some(Role::Saved));
        assert_eq!(register_role("f12"), Some(Role::Special));
        assert_eq!(register_role("$Status"), Some(Role::Special));
        // ARM.
        assert_eq!(register_role("r0"), Some(Role::Argument));
        assert_eq!(register_role("r7"), Some(Role::Saved));
        assert_eq!(register_role("lr"), Some(Role::Return));
        assert_eq!(register_role("cpsr_c"), Some(Role::Special));
        // x86.
        assert_eq!(register_role("EAX"), Some(Role::Return));
        assert_eq!(register_role("esi"), Some(Role::Saved));
        assert_eq!(register_role("xmm3"), Some(Role::Special));
        // Words that are not registers.
        assert_eq!(register_role("a4"), None);
        assert_eq!(register_role("loop"), None);
        assert_eq!(register_role("$0010"), None);
    }

    #[test]
    fn knows_a_branch_on_each_console() {
        assert!(is_branch("jal", "ps2"));
        assert!(is_branch("BNEL", "ps2"));
        assert!(!is_branch("break", "ps2"));
        assert!(!is_branch("addiu", "ps2"));
        assert!(is_branch("blne", "nds"));
        assert!(is_branch("bx", "nds"));
        assert!(!is_branch("bic", "nds"));
        assert!(is_branch("jnz", "xbox"));
        assert!(is_branch("call", "xbox"));
        assert!(!is_branch("mov", "xbox"));
    }

    #[test]
    fn reads_colours_and_falls_back_to_code_designers() {
        assert_eq!(parse_colour("#9cdcfe"), Some(rgb(0x9cdcfe)));
        assert_eq!(parse_colour("f00"), Some(rgb(0xff0000)));
        assert_eq!(parse_colour("red"), None);
        let p =
            Palette::from_lookup(|k| (k == "codeColors.registers.argument").then(|| rgb(0xff0000)));
        assert_eq!(p.register("a0"), Some(rgb(0xff0000)));
        assert_eq!(p.register("v0"), Some(rgb(0xff6b7a)));
        assert_eq!(p.get(Token::Branch), rgb(0xdcdcaa));
    }
}
