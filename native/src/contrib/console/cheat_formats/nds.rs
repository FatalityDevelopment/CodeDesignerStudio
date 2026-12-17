//! Nintendo DS cheat codes (`packs/nds/src/cheats/codes.ts`, `formats.ts`): Action Replay DS (which sites also list
//! as "GameShark"), CodeBreaker DS (unencrypted) and raw codes, each read into one list of operations and written
//! back out in any of the three. A code one device has and another cannot say is refused with its line, never
//! approximated.
//!
//! Action Replay DS, as its handler runs them: 0/1/2 write 32/16/8 bits; 3-6 compare 32 bits and 7-A 16 bits (with
//! a mask in the value's top half), each opening a block closed by D0 (or D1/D2, or the list's end); B loads the
//! offset from memory, D3 sets it and DC adds to it; D4-DB work on the data register; E patches bytes; F copies.
//! CodeBreaker DS (doc.kodewerx.org): 0/1/2 write 8/16/32 bits, 3 adds, 4 writes a run, 5 copies, 6 writes through
//! a pointer, 7 does OR/AND/XOR, D tests memory (16 or 8 bits) and runs the next ZZ lines when it holds. Its game
//! line (8000YYYY XXXXXXXX) and hooks (F) set up the device and are dropped; a list whose game line is 0000YYYY is
//! encrypted, which Studio cannot read.
//! Raw: CodeBreaker's writes and D tests, nothing else: what an address and a value say.

use crate::platform::cheats::{CheatFormat, OptionValues};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
    S8,
    S16,
    S32,
}

impl Size {
    fn bits(self) -> u32 {
        match self {
            Size::S8 => 8,
            Size::S16 => 16,
            Size::S32 => 32,
        }
    }
    fn mask(self) -> u32 {
        match self {
            Size::S8 => 0xff,
            Size::S16 => 0xffff,
            Size::S32 => 0xffff_ffff,
        }
    }
    /// Action Replay's size field (0 = 32-bit).
    fn ar_index(self) -> u32 {
        match self {
            Size::S32 => 0,
            Size::S16 => 1,
            Size::S8 => 2,
        }
    }
    /// CodeBreaker's and raw codes' size field (0 = 8-bit).
    fn cb_index(self) -> u32 {
        match self {
            Size::S8 => 0,
            Size::S16 => 1,
            Size::S32 => 2,
        }
    }
}

/// memory TEST value
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Test {
    Eq,
    Ne,
    Lt,
    Gt,
}

const CB_TESTS: [Test; 4] = [Test::Eq, Test::Ne, Test::Lt, Test::Gt];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BitOp {
    Or,
    And,
    Xor,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Write {
        size: Size,
        addr: u32,
        value: u32,
    },
    /// memory += value (wrapping).
    Add {
        size: Size,
        addr: u32,
        value: u32,
    },
    Bits {
        op: BitOp,
        size: Size,
        addr: u32,
        value: u32,
    },
    Copy {
        dst: u32,
        src: u32,
        len: u32,
    },
    /// [[ptr] + offset] = value
    Pointer {
        size: Size,
        ptr: u32,
        offset: u32,
        value: u32,
    },
    /// Runs body when (memory & ~mask) TEST value.
    If {
        size: Size,
        test: Test,
        addr: u32,
        value: u32,
        mask: u32,
        body: Vec<Op>,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Op {
    line: usize,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DsFormat {
    Ar,
    Cb,
    Raw,
}

fn hex8(n: u32) -> String {
    format!("{n:08X}")
}

fn fail<T>(line: usize, text: impl std::fmt::Display) -> Result<T, String> {
    Err(format!("Line {line}: {text}"))
}

#[derive(Clone, Copy)]
struct CodeLine {
    a: u32,
    b: u32,
    line: usize,
}

/// `AAAAAAAA VVVVVVVV` (or with a colon between).
pub fn code_line(t: &str) -> Option<(u32, u32)> {
    let t = t.trim();
    if t.len() < 17 || !t.is_char_boundary(8) || !t.is_char_boundary(t.len() - 8) {
        return None;
    }
    let (a, rest) = t.split_at(8);
    let (sep, b) = rest.split_at(rest.len() - 8);
    let hex = |s: &str| s.bytes().all(|c| c.is_ascii_hexdigit());
    if !hex(a) || !hex(b) || sep.is_empty() || !sep.chars().all(|c| c.is_whitespace() || c == ':') {
        return None;
    }
    Some((
        u32::from_str_radix(a, 16).ok()?,
        u32::from_str_radix(b, 16).ok()?,
    ))
}

enum Group<'a> {
    Text(&'a str),
    Codes(Vec<CodeLine>),
}

/// The text in groups: runs of code lines, and the lines between them (titles, notes) kept as they are.
fn groups(text: &str) -> Vec<Group<'_>> {
    let mut out: Vec<Group> = Vec::new();
    for (i, t) in text.split('\n').enumerate() {
        let t = t.strip_suffix('\r').unwrap_or(t);
        let Some((a, b)) = code_line(t) else {
            out.push(Group::Text(t));
            continue;
        };
        let code = CodeLine { a, b, line: i + 1 };
        match out.last_mut() {
            Some(Group::Codes(list)) => list.push(code),
            _ => out.push(Group::Codes(vec![code])),
        }
    }
    out
}

/// Converts a code list; titles and notes between codes stay. Fails naming the line it cannot convert.
pub fn convert_ds(text: &str, from: DsFormat, to: DsFormat) -> Result<String, String> {
    if from == to {
        return Ok(text.to_owned());
    }
    let mut out: Vec<String> = Vec::new();
    let mut encrypted = false;
    for g in groups(text) {
        let lines = match g {
            Group::Text(t) => {
                out.push(t.to_owned());
                continue;
            }
            Group::Codes(lines) => lines,
        };
        let ops = match from {
            DsFormat::Cb => {
                let (ops, enc) = read_cb(&lines, encrypted)?;
                encrypted = enc;
                ops
            }
            DsFormat::Ar => read_ar(&lines)?,
            DsFormat::Raw => read_raw(&lines)?,
        };
        out.extend(match to {
            DsFormat::Ar => write_ar(&ops)?,
            _ => write_cb(&ops, to)?,
        });
    }
    Ok(out.join("\n"))
}

/// The ops list a path of indexes (into nested test bodies) leads to.
fn body_at<'a>(root: &'a mut Vec<Op>, path: &[usize]) -> &'a mut Vec<Op> {
    let mut list = root;
    for &i in path {
        list = match &mut list[i].kind {
            Kind::If { body, .. } => body,
            _ => unreachable!("a path leads through tests"),
        };
    }
    list
}

// ── Action Replay DS ────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Offset {
    Const(u32),
    Pointer { ptr: u32, plus: u32 },
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
enum Data {
    Const(u32),
    Load {
        size: Size,
        addr: u32,
        ops: Vec<(u32, u32)>,
    },
    Unknown,
}

enum At {
    Addr(u32),
    Pointer { ptr: u32, plus: u32 },
}

struct Block {
    path: Vec<usize>,
    offset: Offset,
    data: Data,
}

fn read_ar(lines: &[CodeLine]) -> Result<Vec<Op>, String> {
    let mut root: Vec<Op> = Vec::new();
    let mut stack: Vec<Block> = Vec::new();
    let mut offset = Offset::Const(0);
    let mut data = Data::Const(0);
    fn push(root: &mut Vec<Op>, stack: &[Block], op: Op) -> usize {
        let body = body_at(root, stack.last().map(|b| b.path.as_slice()).unwrap_or(&[]));
        body.push(op);
        body.len() - 1
    }
    // What a block did to the offset or the data register only holds when it ran.
    fn close(stack: &mut Vec<Block>, offset: &mut Offset, data: &mut Data) {
        let open = stack.pop().unwrap();
        if *offset != open.offset {
            *offset = Offset::Unknown;
        }
        if *data != open.data {
            *data = Data::Unknown;
        }
    }
    let at = |offset: &Offset, field: u32, line: usize| -> Result<At, String> {
        match offset {
            Offset::Const(v) => Ok(At::Addr(field.wrapping_add(*v))),
            Offset::Pointer { ptr, plus } => Ok(At::Pointer {
                ptr: *ptr,
                plus: plus.wrapping_add(field),
            }),
            Offset::Unknown => fail(
                line,
                "the address depends on an offset that cannot be followed.",
            ),
        }
    };
    let const_at = |offset: &Offset, field: u32, line: usize| -> Result<u32, String> {
        match at(offset, field, line)? {
            At::Addr(a) => Ok(a),
            At::Pointer { .. } => fail(line, "reading through a pointer here needs Action Replay."),
        }
    };

    let mut i = 0;
    while i < lines.len() {
        let CodeLine { a, b, line } = lines[i];
        let kind = a >> 28;
        let field = a & 0x0fff_ffff;
        if kind <= 2 {
            let size = [Size::S32, Size::S16, Size::S8][kind as usize];
            let value = b & size.mask();
            let op = match at(&offset, field, line)? {
                At::Addr(addr) => Kind::Write { size, addr, value },
                At::Pointer { ptr, plus } => Kind::Pointer {
                    size,
                    ptr,
                    offset: plus,
                    value,
                },
            };
            push(&mut root, &stack, Op { line, kind: op });
        } else if (3..=0xa).contains(&kind) {
            let mut addr = a & 0x0fff_fffe;
            if a & 1 != 0 || addr == 0 {
                addr = const_at(&offset, addr, line)?;
            }
            let size = if kind <= 6 { Size::S32 } else { Size::S16 };
            let test = [Test::Lt, Test::Gt, Test::Eq, Test::Ne][((kind - 3) % 4) as usize];
            let (value, mask) = if size == Size::S32 {
                (b, 0)
            } else {
                (b & 0xffff, b >> 16)
            };
            let op = Op {
                line,
                kind: Kind::If {
                    size,
                    test,
                    addr,
                    value,
                    mask,
                    body: Vec::new(),
                },
            };
            let index = push(&mut root, &stack, op);
            let mut path = stack.last().map(|b| b.path.clone()).unwrap_or_default();
            path.push(index);
            stack.push(Block {
                path,
                offset: offset.clone(),
                data: data.clone(),
            });
        } else if kind == 0xb {
            let from = const_at(&offset, field, line)?;
            offset = Offset::Pointer { ptr: from, plus: 0 };
        } else if kind == 0xe {
            let start = const_at(&offset, field, line)?;
            let mut bytes: Vec<u8> = Vec::new();
            let mut j = i + 1;
            while (bytes.len() as u64) < u64::from(b) && j < lines.len() {
                for w in [lines[j].a, lines[j].b] {
                    bytes.extend(w.to_le_bytes());
                }
                j += 1;
            }
            if (bytes.len() as u64) < u64::from(b) {
                return fail(line, format!("the E code needs {b} bytes after it."));
            }
            i = j - 1;
            let n = b as usize;
            let mut k = 0;
            while k < n {
                let addr = start.wrapping_add(k as u32);
                let op = if addr % 4 == 0 && k + 4 <= n {
                    k += 4;
                    Kind::Write {
                        size: Size::S32,
                        addr,
                        value: u32::from_le_bytes(bytes[k - 4..k].try_into().unwrap()),
                    }
                } else {
                    k += 1;
                    Kind::Write {
                        size: Size::S8,
                        addr,
                        value: u32::from(bytes[k - 1]),
                    }
                };
                push(&mut root, &stack, Op { line, kind: op });
            }
        } else if kind == 0xf {
            let Offset::Const(src) = offset else {
                return fail(
                    line,
                    "the F code copies from an offset that cannot be followed.",
                );
            };
            push(
                &mut root,
                &stack,
                Op {
                    line,
                    kind: Kind::Copy {
                        dst: field,
                        src,
                        len: b,
                    },
                },
            );
        } else if kind == 0xc {
            return fail(
                line,
                format!(
                    "C{:X} codes (loops, counters, offsets from the code list) need Action Replay.",
                    (a >> 24) & 0xf
                ),
            );
        } else {
            let sub = (a >> 24) & 0xf;
            match sub {
                0 => {
                    if !stack.is_empty() {
                        close(&mut stack, &mut offset, &mut data);
                    }
                }
                1 | 2 => {
                    while !stack.is_empty() {
                        close(&mut stack, &mut offset, &mut data);
                    }
                    if sub == 2 {
                        offset = Offset::Const(0);
                        data = Data::Const(0);
                    }
                }
                3 => offset = Offset::Const(b),
                0xc..=0xf => {
                    offset = match offset {
                        Offset::Const(v) => Offset::Const(v.wrapping_add(b)),
                        Offset::Pointer { ptr, plus } => Offset::Pointer {
                            ptr,
                            plus: plus.wrapping_add(b),
                        },
                        Offset::Unknown => Offset::Unknown,
                    };
                }
                4 => {
                    let op = a & 0xff;
                    match &mut data {
                        Data::Const(v) if op <= 3 => {
                            *v = match op {
                                0 => v.wrapping_add(b),
                                1 => *v | b,
                                2 => *v & b,
                                _ => *v ^ b,
                            };
                        }
                        Data::Load { ops, .. } if op <= 3 => ops.push((op, b)),
                        _ => {
                            return fail(line, "this data register operation needs Action Replay.");
                        }
                    }
                }
                5 => data = Data::Const(b),
                6..=8 => {
                    let size = [Size::S32, Size::S16, Size::S8][(sub - 6) as usize];
                    let addr = const_at(&offset, b, line)?;
                    let kind = match &data {
                        Data::Const(v) => Kind::Write {
                            size,
                            addr,
                            value: v & size.mask(),
                        },
                        Data::Load {
                            size: s,
                            addr: from,
                            ops,
                        } if *from == addr && *s == size && ops.len() == 1 => {
                            let (op, value) = ops[0];
                            let value = value & size.mask();
                            match op {
                                0 => Kind::Add { size, addr, value },
                                _ => Kind::Bits {
                                    op: [BitOp::Or, BitOp::And, BitOp::Xor][(op - 1) as usize],
                                    size,
                                    addr,
                                    value,
                                },
                            }
                        }
                        _ => {
                            return fail(
                                line,
                                "this store from the data register needs Action Replay.",
                            );
                        }
                    };
                    push(&mut root, &stack, Op { line, kind });
                    if let Offset::Const(v) = offset {
                        offset = Offset::Const(v.wrapping_add(size.bits() / 8));
                    }
                }
                _ => {
                    // 9-B: load the data register.
                    let size = [Size::S32, Size::S16, Size::S8][(sub - 9) as usize];
                    data = Data::Load {
                        size,
                        addr: const_at(&offset, b, line)?,
                        ops: Vec::new(),
                    };
                }
            }
        }
        i += 1;
    }
    Ok(root)
}

fn write_ar(ops: &[Op]) -> Result<Vec<String>, String> {
    fn code(out: &mut Vec<String>, a: u32, b: u32) {
        out.push(format!("{} {}", hex8(a), hex8(b)));
    }
    fn addr28(op: &Op, addr: u32) -> Result<u32, String> {
        if addr < 0x1000_0000 {
            Ok(addr)
        } else {
            fail(
                op.line,
                format!("Action Replay cannot reach {}.", hex8(addr)),
            )
        }
    }
    fn emit(out: &mut Vec<String>, list: &[Op]) -> Result<(), String> {
        for op in list {
            match &op.kind {
                Kind::Write { size, addr, value } => {
                    code(out, size.ar_index() << 28 | addr28(op, *addr)?, *value)
                }
                Kind::Add { size, addr, value }
                | Kind::Bits {
                    size, addr, value, ..
                } => {
                    let d4 = match &op.kind {
                        Kind::Bits { op: BitOp::Or, .. } => 1,
                        Kind::Bits { op: BitOp::And, .. } => 2,
                        Kind::Bits { op: BitOp::Xor, .. } => 3,
                        _ => 0,
                    };
                    code(out, 0xd900_0000 + (size.ar_index() << 24), *addr);
                    code(out, 0xd400_0000 | d4, *value);
                    code(out, 0xd600_0000 + (size.ar_index() << 24), *addr);
                    code(out, 0xd300_0000, 0);
                }
                Kind::Copy { dst, src, len } => {
                    code(out, 0xd300_0000, *src);
                    code(out, 0xf000_0000 | addr28(op, *dst)?, *len);
                    code(out, 0xd300_0000, 0);
                }
                Kind::Pointer {
                    size,
                    ptr,
                    offset,
                    value,
                } => {
                    code(out, 0xb000_0000 | addr28(op, *ptr)?, 0);
                    code(out, size.ar_index() << 28 | addr28(op, *offset)?, *value);
                    code(out, 0xd300_0000, 0);
                }
                Kind::If {
                    size,
                    test,
                    addr,
                    value,
                    mask,
                    body,
                } => {
                    let (mut size, mut addr, mut value, mut m) = (*size, *addr, *value, *mask);
                    if size == Size::S8 {
                        // As 16 bits with the other byte masked off.
                        m = if addr & 1 != 0 { 0x00ff } else { 0xff00 };
                        value = if addr & 1 != 0 { value << 8 } else { value };
                        addr &= !1;
                        size = Size::S16;
                    }
                    if addr == 0 || addr & 1 != 0 {
                        return fail(
                            op.line,
                            format!("Action Replay cannot test {}.", hex8(addr)),
                        );
                    }
                    let base = match test {
                        Test::Lt => 0,
                        Test::Gt => 1,
                        Test::Eq => 2,
                        Test::Ne => 3,
                    };
                    if size == Size::S32 {
                        if m != 0 {
                            return fail(op.line, "Action Replay has no masked 32-bit test.");
                        }
                        code(out, (3 + base) << 28 | addr28(op, addr)?, value);
                    } else {
                        code(out, (7 + base) << 28 | addr28(op, addr)?, (m << 16) | value);
                    }
                    emit(out, body)?;
                    code(out, 0xd000_0000, 0);
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    emit(&mut out, ops)?;
    Ok(out)
}

// ── CodeBreaker DS and raw ──────────────────────────────────────────────────

struct CbItem {
    op: Op,
    lines: i64,
    guards: Option<i64>,
}

fn read_cb(lines: &[CodeLine], encrypted_before: bool) -> Result<(Vec<Op>, bool), String> {
    let mut encrypted = encrypted_before;
    let mut flat: Vec<CbItem> = Vec::new();
    let add = |flat: &mut Vec<CbItem>, line: usize, kind: Kind, lines: i64| {
        flat.push(CbItem {
            op: Op { line, kind },
            lines,
            guards: None,
        });
    };
    let mut i = 0;
    while i < lines.len() {
        let CodeLine { a, b, line } = lines[i];
        let kind = a >> 28;
        let addr = a & 0x0fff_ffff;
        // The game line: 8000YYYY (plain) or 0000YYYY (encrypted) and the game's id.
        if a >> 16 == 0x8000 {
            encrypted = false;
            i += 1;
            continue;
        }
        if a >> 16 == 0 && b > 0xff {
            encrypted = true;
            i += 1;
            continue;
        }
        if encrypted {
            return fail(
                line,
                "this CodeBreaker DS list is encrypted (its game line starts 0000); Studio cannot decrypt CodeBreaker DS codes.",
            );
        }
        let next = |i: &mut usize| -> Result<CodeLine, String> {
            if *i + 1 < lines.len() {
                *i += 1;
                Ok(lines[*i])
            } else {
                fail(line, "this code needs a second line.")
            }
        };
        match kind {
            0..=2 => {
                let size = [Size::S8, Size::S16, Size::S32][kind as usize];
                if size != Size::S32 && b > size.mask() {
                    return fail(
                        line,
                        format!("a {}-bit write with a {} value.", size.bits(), hex8(b)),
                    );
                }
                add(
                    &mut flat,
                    line,
                    Kind::Write {
                        size,
                        addr,
                        value: b,
                    },
                    1,
                );
            }
            3 => {
                if a & 0x0800_0000 != 0 {
                    let kind = Kind::Add {
                        size: Size::S32,
                        addr: a & 0x07ff_ffff,
                        value: b,
                    };
                    add(&mut flat, line, kind, 1);
                } else {
                    let size = if (b >> 16) & 0xf != 0 {
                        Size::S16
                    } else {
                        Size::S8
                    };
                    let kind = Kind::Add {
                        size,
                        addr,
                        value: b & size.mask(),
                    };
                    add(&mut flat, line, kind, 1);
                }
            }
            4 => {
                let t = b >> 28;
                if t > 2 {
                    return fail(line, format!("a slider of type {t}."));
                }
                let size = [Size::S32, Size::S16, Size::S8][t as usize];
                let count = (b >> 16) & 0xfff;
                let step = (b & 0xffff) * (size.bits() / 8);
                let CodeLine {
                    a: start, b: inc, ..
                } = next(&mut i)?;
                for k in 0..count {
                    let kind = Kind::Write {
                        size,
                        addr: addr.wrapping_add(k.wrapping_mul(step)),
                        value: start.wrapping_add(k.wrapping_mul(inc)) & size.mask(),
                    };
                    add(&mut flat, line, kind, if k == 0 { 2 } else { 0 });
                }
            }
            5 => {
                let src = next(&mut i)?.a;
                add(
                    &mut flat,
                    line,
                    Kind::Copy {
                        dst: addr,
                        src,
                        len: b,
                    },
                    2,
                );
            }
            6 => {
                let CodeLine {
                    a: offset, b: how, ..
                } = next(&mut i)?;
                if (how >> 24) & 0xf != 0 {
                    return fail(line, "pointer codes with a test need CodeBreaker DS.");
                }
                let bt = how >> 28;
                if bt > 2 {
                    return fail(line, format!("a pointer write of type {bt}."));
                }
                let size = [Size::S8, Size::S16, Size::S32][bt as usize];
                let kind = Kind::Pointer {
                    size,
                    ptr: addr,
                    offset,
                    value: b & size.mask(),
                };
                add(&mut flat, line, kind, 2);
            }
            7 => {
                let t = (b >> 20) & 0xf;
                if t > 2 {
                    return fail(line, format!("a bitwise code of type {t}."));
                }
                let size = if (b >> 16) & 0xf != 0 {
                    Size::S16
                } else {
                    Size::S8
                };
                let kind = Kind::Bits {
                    op: [BitOp::Or, BitOp::And, BitOp::Xor][t as usize],
                    size,
                    addr,
                    value: b & size.mask(),
                };
                add(&mut flat, line, kind, 1);
            }
            0xd => {
                let t = (b >> 20) & 0xf;
                if t > 3 {
                    return fail(line, format!("a CodeBreaker DS test of type {t}."));
                }
                let size = if (b >> 16) & 0xf != 0 {
                    Size::S8
                } else {
                    Size::S16
                };
                let count = match b >> 24 {
                    0 => 1,
                    n => i64::from(n),
                };
                flat.push(CbItem {
                    op: Op {
                        line,
                        kind: Kind::If {
                            size,
                            test: CB_TESTS[t as usize],
                            addr,
                            value: b & size.mask(),
                            mask: 0,
                            body: Vec::new(),
                        },
                    },
                    lines: 1,
                    guards: Some(count),
                });
            }
            0xf => {} // The device's hook.
            0xa => {
                return fail(
                    line,
                    "boot hook codes (A) run as the game starts and cannot be converted.",
                );
            }
            _ => return fail(line, format!("CodeBreaker DS has no type {kind:X} code.")),
        }
        i += 1;
    }
    Ok((nest_cb(flat), encrypted))
}

/// Puts the code lines each D test guards into its body (counted in lines as written: a two-line code counts two).
fn nest_cb(flat: Vec<CbItem>) -> Vec<Op> {
    let mut root: Vec<Op> = Vec::new();
    // Each open test: the path to it and the lines it still guards.
    let mut stack: Vec<(Vec<usize>, i64)> = Vec::new();
    for item in flat {
        let parent = stack.last().map(|(p, _)| p.clone()).unwrap_or_default();
        let body = body_at(&mut root, &parent);
        body.push(item.op);
        let index = body.len() - 1;
        for s in stack.iter_mut() {
            s.1 -= item.lines;
        }
        while stack.last().is_some_and(|s| s.1 <= 0) {
            stack.pop();
        }
        if let Some(guards) = item.guards {
            let mut path = parent;
            path.push(index);
            stack.push((path, guards));
        }
    }
    root
}

fn read_raw(lines: &[CodeLine]) -> Result<Vec<Op>, String> {
    for l in lines {
        let kind = l.a >> 28;
        if kind > 2 && kind != 0xd {
            return fail(
                l.line,
                format!(
                    "raw codes write (0, 1, 2) and test (D); {} is neither.",
                    hex8(l.a)
                ),
            );
        }
        if l.a >> 16 == 0x8000 {
            return fail(l.line, "a CodeBreaker DS game line is not a raw code.");
        }
    }
    Ok(read_cb(lines, false)?.0)
}

fn write_cb(ops: &[Op], to: DsFormat) -> Result<Vec<String>, String> {
    let device = if to == DsFormat::Cb {
        "CodeBreaker DS"
    } else {
        "Raw codes"
    };
    let addr28 = |op: &Op, addr: u32| -> Result<u32, String> {
        if addr < 0x1000_0000 {
            Ok(addr)
        } else {
            fail(op.line, format!("{device} cannot reach {}.", hex8(addr)))
        }
    };
    let needs_cb = |op: &Op, what: &str| -> Result<(), String> {
        if to == DsFormat::Raw {
            fail(
                op.line,
                format!(
                    "raw codes cannot say {what}; convert to CodeBreaker DS or Action Replay DS."
                ),
            )
        } else {
            Ok(())
        }
    };
    let mut out: Vec<String> = Vec::new();
    fn code(out: &mut Vec<String>, a: u32, b: u32) {
        out.push(format!("{} {}", hex8(a), hex8(b)));
    }
    // An explicit stack in place of recursion: each entry is a list and where in it, and the open test it is the
    // body of (as it will be written, and where its D line goes in the output).
    struct OpenTest<'a> {
        op: &'a Op,
        size: Size,
        addr: u32,
        value: u32,
        test: u32,
        at: usize,
    }
    struct Frame<'a> {
        list: &'a [Op],
        next: usize,
        test: Option<OpenTest<'a>>,
    }
    let mut frames = vec![Frame {
        list: ops,
        next: 0,
        test: None,
    }];
    while let Some(frame) = frames.last_mut() {
        let Some(op) = frame.list.get(frame.next) else {
            let done = frames.pop().unwrap();
            if let Some(t) = done.test {
                let count = out.len() - t.at - 1;
                if count == 0 {
                    out.pop();
                    continue;
                }
                if count > 0xff {
                    return fail(
                        t.op.line,
                        format!("{device} can guard at most 255 lines with a test."),
                    );
                }
                out[t.at] = format!(
                    "{} {}",
                    hex8(0xd000_0000 | addr28(t.op, t.addr)?),
                    hex8(
                        ((count as u32) << 24)
                            | (t.test << 20)
                            | if t.size == Size::S8 { 0x1_0000 } else { 0 }
                            | (t.value & t.size.mask())
                    )
                );
            }
            continue;
        };
        frame.next += 1;
        match &op.kind {
            Kind::Write { size, addr, value } => code(
                &mut out,
                (size.cb_index() << 28) | addr28(op, *addr)?,
                *value,
            ),
            Kind::Add { size, addr, value } => {
                needs_cb(op, "an increment")?;
                if *size == Size::S32 {
                    if *addr >= 0x0800_0000 {
                        return fail(
                            op.line,
                            format!("CodeBreaker DS cannot add to {}.", hex8(*addr)),
                        );
                    }
                    code(&mut out, 0x3800_0000 | addr, *value);
                } else {
                    let wide = if *size == Size::S16 { 0x1_0000 } else { 0 };
                    code(&mut out, 0x3000_0000 | addr28(op, *addr)?, wide | value);
                }
            }
            Kind::Bits {
                op: bit,
                size,
                addr,
                value,
            } => {
                needs_cb(op, "OR, AND or XOR")?;
                if *size == Size::S32 {
                    return fail(op.line, "CodeBreaker DS has no 32-bit OR, AND or XOR.");
                }
                let index = match bit {
                    BitOp::Or => 0,
                    BitOp::And => 1,
                    BitOp::Xor => 2,
                };
                let wide = if *size == Size::S16 { 0x1_0000 } else { 0 };
                code(
                    &mut out,
                    0x7000_0000 | addr28(op, *addr)?,
                    (index << 20) | wide | value,
                );
            }
            Kind::Copy { dst, src, len } => {
                needs_cb(op, "a copy")?;
                code(&mut out, 0x5000_0000 | addr28(op, *dst)?, *len);
                code(&mut out, *src, 0);
            }
            Kind::Pointer {
                size,
                ptr,
                offset,
                value,
            } => {
                needs_cb(op, "a pointer write")?;
                code(&mut out, 0x6000_0000 | addr28(op, *ptr)?, *value);
                code(&mut out, *offset, size.cb_index() << 28);
            }
            Kind::If {
                size,
                test,
                addr,
                value,
                mask,
                body,
            } => {
                let (mut size, mut addr, mut value) = (*size, *addr, *value);
                // A test of one byte (the other masked off) is an 8-bit test.
                if size == Size::S16 && *mask == 0xff00 {
                    size = Size::S8;
                } else if size == Size::S16 && *mask == 0x00ff && value & 0xff == 0 {
                    size = Size::S8;
                    addr = addr.wrapping_add(1);
                    value >>= 8;
                } else if *mask != 0 {
                    return fail(op.line, format!("{device} cannot test with a mask."));
                }
                if size == Size::S32 {
                    return fail(op.line, format!("{device} cannot test 32 bits."));
                }
                let at = out.len();
                code(&mut out, 0, 0);
                frames.push(Frame {
                    list: body,
                    next: 0,
                    test: Some(OpenTest {
                        op,
                        size,
                        addr,
                        value,
                        test: CB_TESTS.iter().position(|x| x == test).unwrap_or(0) as u32,
                        at,
                    }),
                });
            }
        }
    }
    Ok(out)
}

// ── Telling them apart ──────────────────────────────────────────────────────

/// How likely the text is each format (Action Replay, CodeBreaker, raw): Action Replay's terminators and 32-bit 0
/// writes, CodeBreaker's game line and its own code types, raw for 32-bit 2 writes without them. With nothing to
/// tell, Action Replay.
fn detect_ds(text: &str) -> (f64, f64, f64) {
    let (mut ar, mut cb, mut plain, mut codes) = (0f64, 0f64, 0f64, 0);
    for g in groups(text) {
        let Group::Codes(lines) = g else { continue };
        for CodeLine { a, b, .. } in lines {
            codes += 1;
            let kind = a >> 28;
            if a >> 16 == 0x8000 || (a >> 16 == 0 && b > 0xff) {
                cb += 3.;
            } else if kind == 0xd && a & 0x00ff_ffff == 0 {
                ar += 2.;
            } else if kind == 0 && b > 0xff {
                ar += 1.;
            } else if kind == 2 && b > 0xff {
                cb += 1.;
                plain += 1.;
            } else if [0xb, 0xc, 0xe, 0x8, 0x9].contains(&kind) {
                ar += 1.;
            } else if [0x4, 0x5, 0x7, 0xf].contains(&kind) {
                cb += 0.5;
                ar += 0.5;
            } else if kind <= 2 {
                plain += 0.2;
            }
        }
    }
    if codes == 0 {
        return (0., 0., 0.);
    }
    if ar > cb {
        return (0.8, 0.1, 0.);
    }
    if cb > plain {
        return (0.1, 0.8, 0.2);
    }
    if cb > 0. {
        return (0.1, 0.5, 0.6);
    }
    // Nothing tells them apart (small writes only): most DS codes are Action Replay's.
    (0.6, 0.3, 0.4)
}

fn format_of(id: &str) -> Option<DsFormat> {
    match id.strip_prefix("nds.")? {
        "ar" => Some(DsFormat::Ar),
        "cb" => Some(DsFormat::Cb),
        "raw" => Some(DsFormat::Raw),
        _ => None,
    }
}

fn convert(text: &str, from: &str, to: &str, _: &OptionValues) -> Result<String, String> {
    let (Some(from), Some(to)) = (format_of(from), format_of(to)) else {
        return Err(format!("Unknown format {from} or {to}."));
    };
    convert_ds(text, from, to)
}

fn detect(text: &str, id: &str) -> f64 {
    let (ar, cb, raw) = detect_ds(text);
    match format_of(id) {
        Some(DsFormat::Ar) => ar,
        Some(DsFormat::Cb) => cb,
        Some(DsFormat::Raw) => raw,
        None => 0.,
    }
}

/// The DS's formats, raw first.
pub fn formats() -> Vec<CheatFormat> {
    [
        (
            "nds.raw",
            "Raw",
            "Plain writes (0 8-bit, 1 16-bit, 2 32-bit) and D tests, as CodeBreaker DS writes them, unencrypted.",
        ),
        (
            "nds.ar",
            "Action Replay DS / GameShark",
            "Action Replay DS codes (0 32-bit, 1 16-bit, 2 8-bit, 3-A tests, B pointers, D2 ends). GameShark DS lists use the same codes.",
        ),
        (
            "nds.cb",
            "CodeBreaker DS (unencrypted)",
            "CodeBreaker DS codes after a 8000YYYY game line. Encrypted lists (game line 0000YYYY) cannot be read.",
        ),
    ]
    .into_iter()
    .map(|(id, name, description)| CheatFormat {
        description,
        raw: id == "nds.raw",
        convert: Some(convert),
        detect: Some(detect),
        ..CheatFormat::new(id, "nds", name)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use DsFormat::{Ar, Cb, Raw};

    fn lines(l: &[&str]) -> String {
        l.join("\n")
    }

    fn conv(text: &str, from: DsFormat, to: DsFormat) -> String {
        convert_ds(text, from, to).unwrap()
    }

    fn error(text: &str, from: DsFormat, to: DsFormat) -> String {
        convert_ds(text, from, to).unwrap_err()
    }

    #[test]
    fn swaps_the_write_sizes_between_action_replay_and_codebreaker() {
        let ar = lines(&[
            "02123456 00000063",
            "12000010 0000FFFF",
            "22000020 000000FF",
        ]);
        let cb = lines(&[
            "22123456 00000063",
            "12000010 0000FFFF",
            "02000020 000000FF",
        ]);
        assert_eq!(conv(&ar, Ar, Cb), cb);
        assert_eq!(conv(&ar, Ar, Raw), cb);
        assert_eq!(conv(&cb, Raw, Ar), ar);
    }

    #[test]
    fn keeps_titles_and_notes_between_codes() {
        let ar = lines(&[
            "Infinite Health",
            "02000100 00000063",
            "",
            "Max Money",
            "02000200 0098967F",
        ]);
        assert_eq!(
            conv(&ar, Ar, Raw),
            lines(&[
                "Infinite Health",
                "22000100 00000063",
                "",
                "Max Money",
                "22000200 0098967F"
            ])
        );
    }

    #[test]
    fn turns_an_action_replay_test_block_into_a_codebreaker_d_test_and_back() {
        let ar = lines(&[
            "92000100 00000040",
            "12000102 00000063",
            "D2000000 00000000",
        ]);
        assert_eq!(
            conv(&ar, Ar, Cb),
            lines(&["D2000100 01000040", "12000102 00000063"])
        );
        assert_eq!(
            conv(&lines(&["D2000100 01000040", "12000102 00000063"]), Cb, Ar),
            lines(&[
                "92000100 00000040",
                "12000102 00000063",
                "D0000000 00000000"
            ])
        );
    }

    #[test]
    fn maps_the_test_directions() {
        // Action Replay 3: value > memory, so memory < value.
        assert_eq!(
            conv(
                &lines(&[
                    "72000100 00000010",
                    "22000000 00000001",
                    "D0000000 00000000"
                ]),
                Ar,
                Cb
            ),
            lines(&["D2000100 01200010", "02000000 00000001"])
        );
        assert_eq!(
            conv(
                &lines(&[
                    "82000100 00000010",
                    "22000000 00000001",
                    "D0000000 00000000"
                ]),
                Ar,
                Cb
            ),
            lines(&["D2000100 01300010", "02000000 00000001"])
        );
    }

    #[test]
    fn reads_an_8_bit_codebreaker_test_as_a_masked_16_bit_action_replay_test_and_back() {
        let cb = lines(&["D2000101 01010005", "02000200 00000001"]);
        let ar = lines(&[
            "92000100 00FF0500",
            "22000200 00000001",
            "D0000000 00000000",
        ]);
        assert_eq!(conv(&cb, Cb, Ar), ar);
        assert_eq!(conv(&ar, Ar, Cb), cb);
    }

    #[test]
    fn counts_a_two_line_code_as_two_lines_of_a_d_test() {
        let cb = lines(&[
            "D2000100 02000001",
            "62000200 00000005",
            "00000010 20000000",
            "22000300 00000001",
        ]);
        assert_eq!(
            conv(&cb, Cb, Ar),
            lines(&[
                "92000100 00000001",
                "B2000200 00000000",
                "00000010 00000005",
                "D3000000 00000000",
                "D0000000 00000000",
                "02000300 00000001",
            ])
        );
    }

    #[test]
    fn converts_pointer_codes_between_action_replay_and_codebreaker_raw_refuses_them() {
        let ar = lines(&[
            "B2000200 00000000",
            "00000010 00000005",
            "D2000000 00000000",
        ]);
        assert_eq!(
            conv(&ar, Ar, Cb),
            lines(&["62000200 00000005", "00000010 20000000"])
        );
        assert!(error(&ar, Ar, Raw).starts_with("Line 2: raw codes cannot say a pointer write"));
    }

    #[test]
    fn converts_increments_to_codebreaker_3_codes_and_back() {
        let ar = lines(&[
            "D9000000 02000300",
            "D4000000 00000001",
            "D6000000 02000300",
            "D2000000 00000000",
        ]);
        assert_eq!(conv(&ar, Ar, Cb), "3A000300 00000001");
        assert_eq!(
            conv("3A000300 00000001", Cb, Ar),
            lines(&[
                "D9000000 02000300",
                "D4000000 00000001",
                "D6000000 02000300",
                "D3000000 00000000",
            ])
        );
        assert_eq!(
            conv("32000300 00010002", Cb, Ar),
            lines(&[
                "DA000000 02000300",
                "D4000000 00000002",
                "D7000000 02000300",
                "D3000000 00000000",
            ])
        );
    }

    #[test]
    fn follows_a_constant_offset_into_plain_writes() {
        let ar = lines(&[
            "D3000000 02000000",
            "00000100 00000001",
            "DC000000 00000010",
            "10000100 00000002",
            "D2000000 00000000",
        ]);
        assert_eq!(
            conv(&ar, Ar, Raw),
            lines(&["22000100 00000001", "12000110 00000002"])
        );
    }

    #[test]
    fn expands_action_replay_e_patches_into_writes() {
        let ar = lines(&["E2000000 00000006", "44332211 00006655"]);
        assert_eq!(
            conv(&ar, Ar, Raw),
            lines(&[
                "22000000 44332211",
                "02000004 00000055",
                "02000005 00000066"
            ])
        );
    }

    #[test]
    fn expands_codebreaker_sliders_into_writes() {
        assert_eq!(
            conv(&lines(&["42000000 10030001", "00000005 00000002"]), Cb, Raw),
            lines(&[
                "12000000 00000005",
                "12000002 00000007",
                "12000004 00000009"
            ])
        );
    }

    #[test]
    fn drops_the_codebreaker_game_line_and_hooks_and_refuses_encrypted_lists() {
        assert_eq!(
            conv(&lines(&["8000ABCD 41424344", "22000000 00000001"]), Cb, Ar),
            "02000000 00000001"
        );
        let e = error(&lines(&["0000ABCD 41424344", "12345678 9ABCDEF0"]), Cb, Ar);
        assert!(e.starts_with("Line 2: ") && e.contains("encrypted"), "{e}");
    }

    #[test]
    fn refuses_what_the_target_cannot_say_naming_the_line() {
        assert!(
            error(
                "52000000 0000000A\n02000000 00000001\nD0000000 00000000",
                Ar,
                Cb
            )
            .starts_with("Line 1: CodeBreaker DS cannot test 32 bits")
        );
        assert!(error("C0000000 00000004", Ar, Cb).starts_with("Line 1: C0 codes"));
        assert!(
            error("92000100 F0000040\n22000000 00000001", Ar, Cb)
                .contains("cannot test with a mask")
        );
    }

    #[test]
    fn tells_action_replay_by_its_terminators_and_codebreaker_by_its_game_line() {
        let ar = detect_ds(&lines(&[
            "92000100 00000040",
            "12000102 00000063",
            "D2000000 00000000",
        ]));
        assert!(ar.0 > ar.1);
        let cb = detect_ds(&lines(&["8000ABCD 41424344", "22000000 00000001"]));
        assert!(cb.1 > cb.0);
        assert_eq!(detect_ds("Just a title").2, 0.);
        let small = detect_ds("02000100 00000063");
        assert!(small.0 > small.1.max(small.2));
        let raw = detect_ds("22000100 12345678");
        assert!(raw.2 > raw.0);
    }

    #[test]
    fn writes_bytes_on_the_arm9_bus_with_the_widest_aligned_writes() {
        use crate::contrib::console::consoles::write_codes;
        assert_eq!(
            write_codes("nds", "arm9", 0x0200_0001, &[1, 2, 3, 4, 5, 6, 7]).unwrap(),
            [
                "02000001 00000001",
                "12000002 00000302",
                "22000004 07060504"
            ]
        );
        assert_eq!(
            write_codes("nds", "main-ram", 0x10, &[9]).unwrap(),
            ["02000010 00000009"]
        );
        assert!(write_codes("nds", "vram-a", 0, &[1]).is_none());
    }
}
