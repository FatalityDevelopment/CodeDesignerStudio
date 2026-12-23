//! What differs between the consoles Studio debugs (`web/src/contrib/console/cdsDialects.ts`, the packs'
//! `src/cheats/formats.ts`): each console's Code Designer Script dialect (which emulator compiles it, the cheat format
//! its codes come out in, the CPU it is applied to, its words for highlighting) and the raw codes that write a value
//! in its memory. The PS2's (R5900, Ps2Emulator's `ps2 cds`), the DS's (ARM and Thumb, NdsEmulator's `nds cds`) and
//! the Xbox's (x86 in Intel syntax, XboxEmulator's `xbox cds`).

use super::cdp::pb;

/// A console's script dialect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dialect {
    /// The console id ("ps2"), whose emulator compiles the dialect.
    pub console: &'static str,
    /// The format its codes are in for the cheat engine.
    pub format: &'static str,
    /// The CPU it is applied to when the result names none, by each id emulators give it.
    pub cpus: &'static [&'static str],
    pub directives: &'static [&'static str],
    pub mnemonics: &'static [&'static str],
    pub registers: &'static [&'static str],
    /// `$name` is a register (the PS2's `$a0`); else `$` starts a hex number.
    pub dollar_registers: bool,
}

const PS2_DIRECTIVES: &[&str] = &[
    "address",
    "hexcode",
    "string",
    "setreg",
    "li",
    "la",
    "load",
    "store",
    "mem",
    "pointer",
    "scope",
    "freeze",
    "cond",
    "endcond",
    "timer",
    "endtimer",
    "assert",
    "breakpoint",
    "watchpoint",
    "log",
    "print",
];
const NDS_DIRECTIVES: &[&str] = &[
    "address",
    "arm",
    "thumb",
    "cpu",
    "hexcode",
    "halfcode",
    "bytecode",
    "string",
    "align",
    "pool",
    "setreg",
    "li",
    "la",
    "load.w",
    "load.h",
    "load.b",
    "load.sh",
    "load.sb",
    "store.w",
    "store.h",
    "store.b",
    "mem",
    "pointer",
    "scope",
    "freeze",
    "cond",
    "endcond",
    "timer",
    "endtimer",
    "assert",
    "breakpoint",
    "watchpoint",
    "log",
    "print",
];
const XBOX_DIRECTIVES: &[&str] = &[
    "address",
    "hexcode",
    "halfcode",
    "bytecode",
    "string",
    "align",
    "setreg",
    "mem",
    "pointer",
    "scope",
    "freeze",
    "cond",
    "endcond",
    "timer",
    "endtimer",
    "assert",
    "breakpoint",
    "watchpoint",
    "log",
    "print",
];
/// The preprocessor's words, the same in every dialect.
pub const PREPROCESSOR: &[&str] = &[
    "const",
    "alias",
    "macro",
    "endmacro",
    "include",
    "if",
    "else",
    "endif",
    "while",
    "endwhile",
    "repeat",
    "endrepeat",
    "function",
    "extern",
    "at",
    "return",
];
const PS2_MNEMONICS: &[&str] = &[
    "add", "addi", "addiu", "addu", "and", "andi", "beq", "beql", "bgez", "bgezal", "bgezall",
    "bgezl", "bgtz", "bgtzl", "blez", "blezl", "bltz", "bltzal", "bltzall", "bltzl", "bne", "bnel",
    "break", "dadd", "daddi", "daddiu", "daddu", "div", "divu", "dsll", "dsll32", "dsllv", "dsra",
    "dsra32", "dsrav", "dsrl", "dsrl32", "dsrlv", "dsub", "dsubu", "j", "jal", "jalr", "jr", "lb",
    "lbu", "ld", "ldl", "ldr", "lh", "lhu", "lq", "lui", "lw", "lwl", "lwr", "lwu", "lwc1", "mfhi",
    "mflo", "mthi", "mtlo", "movn", "movz", "mult", "multu", "nor", "or", "ori", "sb", "sd", "sdl",
    "sdr", "sh", "sll", "sllv", "slt", "slti", "sltiu", "sltu", "sq", "sra", "srav", "srl", "srlv",
    "sub", "subu", "sw", "swl", "swr", "swc1", "sync", "syscall", "xor", "xori", "mfc0", "mtc0",
    "mfc1", "mtc1", "add.s", "sub.s", "mul.s", "div.s", "mov.s", "neg.s", "abs.s", "sqrt.s",
    "cvt.s.w", "cvt.w.s", "c.eq.s", "c.lt.s", "c.le.s", "bc1t", "bc1f", "bc1tl", "bc1fl", "mult1",
    "div1", "mflo1", "mfhi1", "pand", "por", "pxor", "pnor", "paddw", "psubw", "pcpyld", "pcpyud",
    "pextlw", "nop", "move", "b", "beqz", "bnez", "not", "neg", "negu", "blt", "bgt", "ble", "bge",
    "bltu", "bgtu", "bleu", "bgeu",
];
const NDS_MNEMONICS: &[&str] = &[
    "adc", "adcs", "add", "adds", "adr", "and", "ands", "asr", "asrs", "b", "bic", "bics", "bkpt",
    "bl", "blx", "bx", "cdp", "clz", "cmn", "cmp", "eor", "eors", "ldc", "ldm", "ldmia", "ldmfd",
    "ldr", "ldrb", "ldrd", "ldrh", "ldrsb", "ldrsh", "lsl", "lsls", "lsr", "lsrs", "mcr", "mla",
    "mov", "movs", "mrc", "mrs", "msr", "mul", "muls", "mvn", "mvns", "neg", "negs", "nop", "orr",
    "orrs", "pld", "pop", "push", "qadd", "qdadd", "qdsub", "qsub", "ror", "rors", "rrx", "rsb",
    "rsbs", "rsc", "sbc", "sbcs", "smlabb", "smlal", "smlawb", "smulbb", "smull", "smulwb", "stc",
    "stm", "stmia", "stmfd", "str", "strb", "strd", "strh", "sub", "subs", "swi", "swp", "swpb",
    "teq", "tst", "umlal", "umull",
];
const XBOX_MNEMONICS: &[&str] = &[
    "aaa", "adc", "add", "and", "call", "cbw", "cdq", "clc", "cld", "cli", "cmc", "cmp", "cmps",
    "cwd", "cwde", "dec", "div", "enter", "hlt", "idiv", "imul", "inc", "int", "into", "iret",
    "ja", "jae", "jb", "jbe", "jc", "je", "jg", "jge", "jl", "jle", "jmp", "jna", "jnae", "jnb",
    "jnbe", "jnc", "jne", "jng", "jnge", "jnl", "jnle", "jno", "jnp", "jns", "jnz", "jo", "jp",
    "jpe", "jpo", "js", "jz", "lahf", "lea", "leave", "lods", "loop", "mov", "movs", "movsx",
    "movzx", "mul", "neg", "nop", "not", "or", "pop", "popad", "popfd", "push", "pushad", "pushfd",
    "rcl", "rcr", "ret", "rol", "ror", "sahf", "sal", "sar", "sbb", "scas", "seta", "setb", "sete",
    "setg", "setl", "setne", "shl", "shr", "stc", "std", "sti", "stos", "sub", "test", "xchg",
    "xor", "fld", "fst", "fstp", "fadd", "fsub", "fmul", "fdiv", "fild", "fistp", "movss", "movsd",
    "addss", "subss", "mulss", "divss",
];
const PS2_REGISTERS: &[&str] = &[
    "zero", "at", "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6",
    "t7", "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "t8", "t9", "k0", "k1", "gp", "sp", "fp",
    "ra",
];
const NDS_REGISTERS: &[&str] = &[
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp", "lr",
    "pc", "cpsr", "spsr",
];
const XBOX_REGISTERS: &[&str] = &[
    "eax", "ebx", "ecx", "edx", "esi", "edi", "ebp", "esp", "ax", "bx", "cx", "dx", "si", "di",
    "bp", "sp", "al", "ah", "bl", "bh", "cl", "ch", "dl", "dh", "cs", "ds", "es", "fs", "gs", "ss",
    "byte", "word", "dword", "qword", "ptr", "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5",
    "xmm6", "xmm7", "st0", "st1",
];

pub const PS2: Dialect = Dialect {
    console: "ps2",
    format: "ps2-raw",
    cpus: &["ee"],
    directives: PS2_DIRECTIVES,
    mnemonics: PS2_MNEMONICS,
    registers: PS2_REGISTERS,
    dollar_registers: true,
};
pub const NDS: Dialect = Dialect {
    console: "nds",
    format: "nds-ar",
    cpus: &["arm9"],
    directives: NDS_DIRECTIVES,
    mnemonics: NDS_MNEMONICS,
    registers: NDS_REGISTERS,
    dollar_registers: false,
};
pub const XBOX: Dialect = Dialect {
    console: "xbox",
    format: "xbox-raw",
    cpus: &["ia32", "x86"],
    directives: XBOX_DIRECTIVES,
    mnemonics: XBOX_MNEMONICS,
    registers: XBOX_REGISTERS,
    dollar_registers: false,
};

impl Dialect {
    /// The described CPU scripts are applied to.
    pub fn cpu<'a>(&self, d: &'a pb::TargetDescription) -> Option<&'a pb::Cpu> {
        self.cpus
            .iter()
            .find_map(|id| d.cpus.iter().find(|c| c.id == *id))
    }
}

/// The dialect of a console whose emulator compiles scripts.
pub fn dialect(console: &str) -> Option<Dialect> {
    [PS2, NDS, XBOX].into_iter().find(|d| d.console == console)
}

/// The console a script is for: from a line only one dialect has (`cpu arm7`, `thumb`: the DS; `eax`, `dword ptr`:
/// the Xbox; `$v0`, `$ra`: the PS2), else `fallback` when it has a dialect, else the PS2.
pub fn script_console(source: &str, fallback: Option<&str>) -> &'static str {
    let lower = source.to_lowercase();
    let ds = lower.lines().any(|l| {
        let code = l
            .split("//")
            .next()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .split('@')
            .next()
            .unwrap_or("")
            .trim();
        matches!(code, "arm" | "thumb" | "cpu arm9" | "cpu arm7")
    });
    if ds {
        return "nds";
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '$')
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| {
        matches!(
            *w,
            "eax" | "ebx" | "ecx" | "edx" | "esi" | "edi" | "ebp" | "esp" | "ptr"
        )
    }) {
        return "xbox";
    }
    if words.iter().any(|w| {
        w.strip_prefix('$').is_some_and(|r| {
            matches!(
                r,
                "zero" | "at" | "v0" | "v1" | "gp" | "sp" | "ra" | "k0" | "k1"
            ) || (r.len() == 2
                && (r.starts_with('t') || r.starts_with('s'))
                && r[1..].chars().all(|c| c.is_ascii_digit()))
        })
    }) {
        return "ps2";
    }
    match fallback.and_then(dialect) {
        Some(d) => d.console,
        None => "ps2",
    }
}

/// Raw codes `0AAAAAAA`/`1AAAAAAA`/`2AAAAAAA` writing `bytes` at `at`, the widest each step allows.
fn widths(at: u32, bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let a = at + i as u32;
        if a.is_multiple_of(4) && i + 4 <= bytes.len() {
            out.push(format!(
                "{:08X} {:08X}",
                0x2000_0000 | a,
                u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap())
            ));
            i += 4;
        } else if a.is_multiple_of(2) && i + 2 <= bytes.len() {
            out.push(format!(
                "{:08X} {:08X}",
                0x1000_0000 | a,
                u16::from_le_bytes([bytes[i], bytes[i + 1]])
            ));
            i += 2;
        } else {
            out.push(format!("{a:08X} {:08X}", bytes[i]));
            i += 1;
        }
    }
    out
}

/// Raw cheat codes that write `bytes` at `address` of `space` on `console`, as its cheat engine runs them; None where
/// codes cannot reach (another space, past what an address field holds).
pub fn write_codes(console: &str, space: &str, address: u64, bytes: &[u8]) -> Option<Vec<String>> {
    let base: u64 = match (console, space) {
        // The PS2: EE RAM, by its own offset or through the EE's bus (kseg0/1 mirrors fold to RAM).
        ("ps2", "ee-ram") => address & 0x01ff_ffff,
        ("ps2", "ee") if (address & 0x1fff_ffff) < 0x0200_0000 => address & 0x01ff_ffff,
        // The DS: main RAM (4 MiB, mirrored) at 02000000 on the ARM9's bus, or the ARM9's bus itself.
        ("nds", "main-ram") => 0x0200_0000 + (address & 0x003f_ffff),
        ("nds", "arm9") => address,
        // The Xbox: the CPU's linear addresses.
        ("xbox", "ia32" | "x86") => address,
        _ => return None,
    };
    if base + bytes.len() as u64 > 0x1000_0000 {
        return None;
    }
    Some(widths(base as u32, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_scripts_console_by_its_lines() {
        assert_eq!(script_console("cpu arm7\nmov r0, #1", None), "nds");
        assert_eq!(script_console("thumb // here", None), "nds");
        assert_eq!(script_console("mov eax, dword ptr [0x1000]", None), "xbox");
        assert_eq!(script_console("lw $t0, 0($sp)", None), "ps2");
        assert_eq!(script_console("20123456 000003E8", Some("nds")), "nds");
        assert_eq!(script_console("20123456 000003E8", Some("gb")), "ps2");
    }

    #[test]
    fn writes_values_as_each_consoles_raw_codes() {
        assert_eq!(
            write_codes("ps2", "ee-ram", 0x0034_7A50, &[0xE7, 0x03]).unwrap(),
            ["10347A50 000003E7"]
        );
        assert_eq!(
            write_codes("ps2", "ee", 0x8010_0000, &1000u32.to_le_bytes()).unwrap(),
            ["20100000 000003E8"]
        );
        assert_eq!(
            write_codes("nds", "main-ram", 0x10, &[1, 0, 0, 0]).unwrap(),
            ["22000010 00000001"]
        );
        assert_eq!(
            write_codes("xbox", "ia32", 0x0001_0001, &[1, 2, 3]).unwrap(),
            ["00010001 00000001", "10010002 00000302"]
        );
        assert!(write_codes("xbox", "ee-ram", 0, &[1]).is_none());
        assert!(write_codes("nds", "arm7", 0, &[1]).is_none());
    }
}
