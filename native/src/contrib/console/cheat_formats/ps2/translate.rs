//! Translating code types between devices (`packs/ps2/src/cheats/omni/translate.ts`): the "standard" family (Action
//! Replay 1/2, CodeBreaker, GameShark 3 and plain raw codes, which differ in a few commands) and Action Replay MAX,
//! whose commands are its own. Ported from omniconvert's translate.c (Pyriel; GPL-2.0-or-later). Three slips in the
//! original are fixed, marked "Fixed:".

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Ar1,
    Ar2,
    Armax,
    Cb,
    Gs3,
    Std,
}

const TRANSLATE_ERRORS: [&str; 15] = [
    "Code contains a value increment larger than allowed by the target device.",
    "The target device does not support the copy bytes command.",
    "The target device does not support pointer writes with more than one offset.",
    "The target device does not allow 32-bit pointer writes with offsets.",
    "The target device does not allow offsets > 0xFFFF on 16-bit pointers.",
    "The target device does not allow offsets > 0xFFFFFF on 8-bit pointers.",
    "The target device does not support bitwise operations (type 7).",
    "The target device does not support timer codes.",
    "The target device does not support the all-off test command.",
    "The target device does not support the comparison specified by the test command.",
    "Single line fill codes are not handled yet.",
    "The target device does not support the size indicated in the pointer write.",
    "The target device does not support the comparison specified by the test command.",
    "The target device does not support the size specified by the test command.",
    "The target device does not support the size specified by the multi-address write.",
];
pub const ERR_INVALID_CODE: u32 = 0xffff;
const ERR_VALUE_INCREMENT: u32 = 1;
const ERR_COPYBYTES: u32 = 2;
const ERR_EXCESS_OFFSETS: u32 = 3;
const ERR_OFFSET_VALUE_32: u32 = 4;
const ERR_OFFSET_VALUE_16: u32 = 5;
const ERR_OFFSET_VALUE_8: u32 = 6;
const ERR_BITWISE: u32 = 7;
const ERR_TIMER: u32 = 8;
const ERR_ALL_OFF: u32 = 9;
const ERR_TEST_TYPE: u32 = 10;
const ERR_PTR_SIZE: u32 = 12;
const ERR_TEST_SIZE: u32 = 14;
const ERR_MA_WRITE_SIZE: u32 = 15;

/// An error number as text (transGetErrorText).
pub fn translate_error(err: u32) -> &'static str {
    err.checked_sub(1)
        .and_then(|i| TRANSLATE_ERRORS.get(i as usize))
        .copied()
        .unwrap_or("The code has an invalid number of 8-digit values, or could not be decrypted. Check the input.")
}

const fn addr(a: u32) -> u32 {
    a & 0x01ff_ffff
}
const fn lohalf(a: u32) -> u32 {
    a & 0xffff
}
const fn hihalf(a: u32) -> u32 {
    (a >> 16) & 0xffff
}
const fn lobyte32(a: u32) -> u32 {
    a & 0xff
}
const fn hibyte32(a: u32) -> u32 {
    (a >> 24) & 0xff
}
const fn std_cmd(a: u32) -> u32 {
    (a >> 28) & 0xf
}
const fn arm_type(a: u32) -> u32 {
    (a >> 27) & 7
}
const fn arm_subtype(a: u32) -> u32 {
    (a >> 30) & 3
}
const fn arm_size(a: u32) -> u32 {
    (a >> 25) & 3
}
const fn make_arm(kind: u32, subtype: u32, size: u32) -> u32 {
    (subtype << 30) | (kind << 27) | size.wrapping_shl(25)
}
const fn make_std(cmd: u32) -> u32 {
    cmd << 28
}
const fn makeword32(v: u32, size: u32) -> u32 {
    if size == 0 {
        (v << 24) | (v << 16) | (v << 8) | v
    } else {
        (v << 16) | v
    }
}
const fn makehalf(v: u32, size: u32) -> u32 {
    if size == 0 {
        ((v << 8) | v) & 0xffff
    } else {
        v
    }
}

// Standard commands
const WRITE_BYTE: u32 = 0;
const WRITE_HALF: u32 = 1;
const WRITE_WORD: u32 = 2;
const INCREMENT_WRITE: u32 = 3;
const WRITE_WORD_MULTI: u32 = 4;
const COPY_BYTES: u32 = 5;
const POINTER_WRITE: u32 = 6;
const BITWISE: u32 = 7;
const ML_TEST: u32 = 8;
const COND_HOOK: u32 = 9;
const ML_WRITE_WORD: u32 = 10;
const TIMER: u32 = 11;
const TEST_ALL: u32 = 12;
const TEST_SINGLE: u32 = 13;
const TEST_MULTI: u32 = 14;
const UNCOND_HOOK: u32 = 15;
const AR2_COND_HOOK: u32 = ML_TEST;
const SIZE_BYTE: u32 = 0;
const SIZE_HALF: u32 = 1;
const SIZE_WORD: u32 = 2;
// AR MAX types and subtypes
const ARM_WRITE: u32 = 0;
const ARM_EQUAL: u32 = 1;
const ARM_NOT_EQUAL: u32 = 2;
const ARM_LESS_SIGNED: u32 = 3;
const ARM_GREATER_SIGNED: u32 = 4;
const ARM_LESS_UNSIGNED: u32 = 5;
const ARM_GREATER_UNSIGNED: u32 = 6;
const ARM_AND: u32 = 7;
const ARM_DIRECT: u32 = 0;
const ARM_POINTER: u32 = 1;
const ARM_INCREMENT: u32 = 2;
const ARM_HOOK: u32 = 3;
const ARM_SKIP_1: u32 = 0;
const ARM_SKIP_2: u32 = 1;
const ARM_SKIP_N: u32 = 2;
const ARM_SKIP_ALL_INV: u32 = 3;
const ARM_CMD_SPECIAL: u32 = 0;
const ARM_CMD_RESUME: u32 = 0x4000_0000;
const ARM_MAX_INCREMENT: u32 = 127;
const ARM_ENABLE_STD: u32 = 0x0003_ff00;
const ARM_ENABLE_INT: u32 = 0x0002_ff01;

const AR_SIZE: [u32; 7] = [
    SIZE_BYTE, SIZE_BYTE, SIZE_BYTE, SIZE_HALF, SIZE_HALF, SIZE_WORD, SIZE_WORD,
];
const STD_SIZE: [u32; 7] = [
    SIZE_BYTE, SIZE_BYTE, SIZE_HALF, SIZE_HALF, SIZE_WORD, SIZE_WORD, SIZE_WORD,
];
const STD_COMP_TO_ARM: [u32; 6] = [
    ARM_EQUAL,
    ARM_NOT_EQUAL,
    ARM_LESS_UNSIGNED,
    ARM_GREATER_UNSIGNED,
    ARM_AND,
    ARM_AND,
];
const VAL_MASK: [u32; 3] = [0xff, 0xffff, 0xffff_ffff];

/// A table entry, or 0 past its end (where the original reads `undefined`, which counts as 0 in its arithmetic).
fn at(table: &[u32], i: u32) -> u32 {
    table.get(i as usize).copied().unwrap_or(0)
}

struct Ctx<'a> {
    in_dev: Device,
    out_dev: Device,
    src: &'a [u32],
    dest: Vec<u32>,
    i: usize,
}

impl Ctx<'_> {
    /// A source word, or 0 past the end.
    fn w(&self, i: usize) -> u32 {
        self.src.get(i).copied().unwrap_or(0)
    }
    fn len(&self) -> usize {
        self.src.len()
    }
}

fn is_ar(d: Device) -> bool {
    matches!(d, Device::Ar1 | Device::Ar2)
}

fn std_to_max(c: &mut Ctx) -> u32 {
    let at0 = c.i;
    let src = c.src;
    let code = |k: usize| src.get(at0 + k).copied().unwrap_or(0);
    let command = std_cmd(code(0));
    let mut ret = 0;
    match command {
        WRITE_BYTE | WRITE_HALF | WRITE_WORD => {
            let (a, v) = (code(0), code(1));
            c.dest
                .extend([make_arm(ARM_WRITE, ARM_DIRECT, command) | addr(a), v]);
            c.i += 2;
        }
        INCREMENT_WRITE => {
            let mut tmp = (code(0) >> 20) & 7;
            let size;
            if is_ar(c.in_dev) {
                size = at(&AR_SIZE, tmp);
                tmp = if tmp & 1 != 0 { 0 } else { 1 };
            } else {
                size = at(&STD_SIZE, tmp);
                tmp = if tmp & 1 != 0 { 1 } else { 0 };
            }
            let value;
            let trans;
            if size == SIZE_WORD {
                trans = 4;
                if at0 + 4 >= c.len() {
                    return ERR_INVALID_CODE;
                }
                value = code(2);
            } else {
                value = lohalf(code(0));
                trans = 2;
            }
            let first = make_arm(ARM_WRITE, ARM_INCREMENT, size) | addr(code(1));
            c.dest.extend([
                first,
                if tmp != 0 {
                    (!value).wrapping_add(1)
                } else {
                    value
                },
            ]);
            c.i += trans;
        }
        WRITE_WORD_MULTI => {
            if at0 + 4 > c.len() {
                return ERR_INVALID_CODE;
            }
            let increment = code(3);
            if increment > ARM_MAX_INCREMENT {
                return ERR_VALUE_INCREMENT;
            }
            let words = [
                ARM_CMD_SPECIAL,
                make_arm(ARM_WRITE, 2, SIZE_WORD) | addr(code(0)),
                code(2),
                ((increment & 0xff) << 24) | (hihalf(code(1)) << 16) | lohalf(code(1)),
            ];
            c.dest.extend(words);
            c.i += 4;
        }
        COPY_BYTES => {
            c.i += 4;
            ret = ERR_COPYBYTES;
        }
        POINTER_WRITE => {
            if at0 + 4 > c.len() {
                return ERR_INVALID_CODE;
            }
            let (size, address, value, count, offset);
            if c.in_dev == Device::Cb {
                size = hihalf(code(2)) & 3;
                address = addr(code(0));
                value = code(1) & at(&VAL_MASK, size);
                count = lohalf(code(2));
                offset = code(3);
            } else {
                let mut s = hibyte32(code(0)) & 0xf;
                if s < 1 && c.in_dev == Device::Gs3 {
                    s = 1;
                }
                size = s;
                // Fixed: the original reads `code & 0xFFFFFF + load offset`, masking with the sum.
                address = (code(0) & 0xff_ffff).wrapping_add(code(1));
                offset = code(2);
                value = code(3) & VAL_MASK.get(size as usize).copied().unwrap_or(0xffff_ffff);
                count = 0;
            }
            c.i += 4;
            if count > 1 {
                c.i += ((count >> 1) << 1) as usize;
                return ERR_EXCESS_OFFSETS;
            }
            if size == SIZE_WORD && offset > 0 {
                return ERR_OFFSET_VALUE_32;
            }
            if size == SIZE_HALF && offset > 0xffff {
                return ERR_OFFSET_VALUE_16;
            }
            if size == SIZE_BYTE && offset > 0xff_ffff {
                return ERR_OFFSET_VALUE_8;
            }
            c.dest.extend([
                make_arm(ARM_WRITE, ARM_POINTER, size) | address,
                (offset << 16) | value,
            ]);
        }
        BITWISE => {
            c.i += 2;
            ret = ERR_BITWISE;
        }
        ML_TEST => {
            if is_ar(c.in_dev) {
                if at0 + 4 > c.len() {
                    return ERR_INVALID_CODE;
                }
                let words = [
                    make_arm(ARM_EQUAL, ARM_SKIP_1, SIZE_WORD) | addr(code(1)),
                    code(2),
                    make_arm(ARM_WRITE, ARM_HOOK, SIZE_WORD) | addr(code(1)),
                    ARM_ENABLE_STD,
                ];
                c.dest.extend(words);
                c.i += 4;
            } else {
                let words = [
                    make_arm(ARM_EQUAL, ARM_SKIP_1, SIZE_HALF) | addr(code(0)),
                    lohalf(code(1)),
                ];
                c.dest.extend(words);
                let hold = c.dest.len() - 2;
                let skip = ((hihalf(code(1)) as usize) << 1) + at0 + 2;
                c.i += 2;
                let mut lines = 0;
                while c.i < c.len() && c.i < skip {
                    ret = std_to_max(c);
                    if ret != 0 {
                        break;
                    }
                    lines += 1;
                }
                if ret == 0 && lines > 1 {
                    if lines == 2 {
                        c.dest[hold] =
                            make_arm(ARM_EQUAL, ARM_SKIP_2, SIZE_HALF) | addr(c.dest[hold]);
                    } else {
                        c.dest[hold] =
                            make_arm(ARM_EQUAL, ARM_SKIP_N, SIZE_HALF) | addr(c.dest[hold]);
                        c.dest.extend([ARM_CMD_SPECIAL, ARM_CMD_RESUME]);
                    }
                }
            }
        }
        COND_HOOK => {
            let words = [
                make_arm(ARM_EQUAL, ARM_SKIP_1, SIZE_WORD) | addr(code(0)),
                code(1),
                make_arm(ARM_WRITE, ARM_HOOK, SIZE_WORD) | addr(code(0)),
                ARM_ENABLE_STD,
            ];
            c.dest.extend(words);
            c.i += 2;
        }
        ML_WRITE_WORD => {
            let words = [
                make_arm(ARM_WRITE, ARM_DIRECT, SIZE_WORD) | addr(code(0)),
                code(1),
            ];
            c.dest.extend(words);
            c.i += 2;
        }
        TIMER => {
            c.i += 2;
            ret = ERR_TIMER;
        }
        TEST_ALL => {
            c.i += 2;
            ret = ERR_ALL_OFF;
        }
        TEST_SINGLE => {
            let tmp = (code(1) >> 20) & 7;
            if tmp > 5 || tmp == 4 {
                return ERR_TEST_TYPE;
            }
            let size = if c.in_dev == Device::Cb {
                (hihalf(code(1)) & 1) ^ 1
            } else {
                SIZE_HALF
            };
            let words = [
                make_arm(STD_COMP_TO_ARM[tmp as usize], ARM_SKIP_1, size) | addr(code(0)),
                lohalf(code(1)),
            ];
            c.dest.extend(words);
            c.i += 2;
        }
        TEST_MULTI => {
            let tmp = (code(1) >> 28) & 7;
            if tmp > 5 || tmp == 4 {
                return ERR_TEST_TYPE;
            }
            let size = if c.in_dev == Device::Cb {
                (hibyte32(code(0)) & 1) ^ 1
            } else {
                SIZE_HALF
            };
            let mut skip = if c.in_dev == Device::Cb {
                hihalf(code(0)) & 0xff
            } else {
                hihalf(code(0)) & 0xfff
            } as usize;
            let count = if skip <= 2 {
                skip as i64 - 1
            } else {
                i64::from(ARM_SKIP_N)
            };
            let words = [
                make_arm(STD_COMP_TO_ARM[tmp as usize], (count & 3) as u32, size) | addr(code(1)),
                lohalf(code(0)),
            ];
            c.dest.extend(words);
            c.i += 2;
            if skip > 2 {
                skip = (skip << 1) + c.i;
                while c.i < c.len() && c.i < skip {
                    ret = std_to_max(c);
                    if ret != 0 {
                        break;
                    }
                }
                if ret == 0 {
                    c.dest.extend([ARM_CMD_SPECIAL, ARM_CMD_RESUME]);
                }
            }
        }
        UNCOND_HOOK => {
            let mut address = addr(code(0));
            let mut value = ARM_ENABLE_STD;
            if matches!(address, 0x10_0008 | 0x10_0000 | 0x20_0000 | 0x20_0008) {
                if code(1) == 0x1fd || code(1) == 0xe {
                    value = ARM_ENABLE_INT;
                } else {
                    address = code(1) & 0x1ff_fffc;
                }
            }
            c.dest
                .extend([make_arm(ARM_WRITE, ARM_HOOK, SIZE_WORD) | address, value]);
            c.i += 2;
        }
        _ => {}
    }
    ret
}

fn other(c: &mut Ctx) -> u32 {
    let (in_dev, out_dev) = (c.in_dev, c.out_dev);
    let at0 = c.i;
    let words = c.src;
    let src = |k: usize| words.get(at0 + k).copied().unwrap_or(0);
    let cmd = src(0) >> 28;
    let copy = |c: &mut Ctx, n: usize| {
        for k in 0..n {
            let w = c.w(at0 + k);
            c.dest.push(w);
        }
        c.i += n;
    };
    match cmd {
        WRITE_BYTE | WRITE_HALF | WRITE_WORD => copy(c, 2),
        INCREMENT_WRITE => {
            let mut a = src(0);
            let size;
            if is_ar(in_dev) {
                if out_dev == Device::Cb || out_dev == Device::Gs3 {
                    a = a.wrapping_sub(0x10000); // zero-based widths
                }
                size = (((a >> 20) & 7).wrapping_sub(1)) & 0xff;
            } else {
                size = (a >> 20) & 7;
                if is_ar(out_dev) {
                    a = a.wrapping_add(0x10000); // one-based widths
                }
            }
            let v = src(1);
            c.dest.extend([a, v]);
            if size > 3 {
                if at0 + 2 >= c.len() {
                    return ERR_INVALID_CODE;
                }
                let words = [src(2), src(3)];
                c.dest.extend(words);
                c.i += 2;
            }
            c.i += 2;
        }
        WRITE_WORD_MULTI => {
            let words = [src(0), src(1)];
            c.dest.extend(words);
            if at0 + 2 >= c.len() {
                return ERR_INVALID_CODE;
            }
            if is_ar(out_dev) && src(3) > 0 {
                return ERR_VALUE_INCREMENT;
            }
            let words = [src(2), src(3)];
            c.dest.extend(words);
            c.i += 4;
        }
        COPY_BYTES => {
            let words = [src(0), src(1)];
            c.dest.extend(words);
            if at0 + 2 >= c.len() {
                return ERR_INVALID_CODE;
            }
            let words = [src(2), src(3)];
            c.dest.extend(words);
            c.i += 4;
        }
        POINTER_WRITE => {
            if at0 + 2 >= c.len() {
                return ERR_INVALID_CODE;
            }
            if out_dev == Device::Std
                || in_dev == Device::Std
                || (out_dev != Device::Cb && in_dev != Device::Cb)
            {
                copy(c, 4);
                return 0;
            }
            if in_dev == Device::Cb {
                if lohalf(src(2)) > 1 {
                    return ERR_EXCESS_OFFSETS;
                }
                let a = addr(src(0));
                let size = hihalf(src(2));
                if size == 0 {
                    return ERR_PTR_SIZE;
                }
                let words = [
                    make_std(POINTER_WRITE) | size.wrapping_shl(24) | (a & 0xff_ffff),
                    a & 0x100_0000,
                    src(3),
                    src(1),
                ];
                c.dest.extend(words);
            } else {
                let mut size = (src(0) >> 24) & 3;
                if size == 0 || size == 3 {
                    size = 1;
                }
                let words = [
                    (src(0) & 0xf0ff_ffff).wrapping_add(src(1)),
                    src(3),
                    1 | (size << 16),
                    src(2),
                ];
                c.dest.extend(words);
            }
            c.i += 4;
        }
        BITWISE => {
            if in_dev == Device::Cb || in_dev == Device::Std {
                if out_dev == Device::Cb || out_dev == Device::Std {
                    let words = [src(0), src(1)];
                    c.dest.extend(words);
                } else {
                    return ERR_BITWISE;
                }
            }
            c.i += 2;
        }
        ML_TEST => {
            if is_ar(in_dev) {
                if at0 + 2 >= c.len() {
                    return ERR_INVALID_CODE;
                }
                if out_dev == Device::Std || is_ar(out_dev) {
                    copy(c, 4);
                } else {
                    let words = [make_std(COND_HOOK) | addr(src(1)), src(2)];
                    c.dest.extend(words);
                    c.i += 4;
                }
            } else if in_dev == Device::Cb || in_dev == Device::Gs3 {
                if out_dev == Device::Std {
                    copy(c, 2);
                } else {
                    return ERR_TEST_TYPE;
                }
            } else {
                if at0 + 2 >= c.len() {
                    return ERR_INVALID_CODE;
                }
                if src(2) >> 28 == 0 {
                    // An AR hook code. Fixed: the original tests DEV_AR2 twice, leaving out AR1.
                    if is_ar(out_dev) {
                        copy(c, 4);
                    } else {
                        let words = [make_std(COND_HOOK) | addr(src(1)), src(2)];
                        c.dest.extend(words);
                        c.i += 4;
                    }
                } else if is_ar(out_dev) {
                    return ERR_TEST_TYPE;
                } else {
                    copy(c, 2);
                }
            }
        }
        COND_HOOK => {
            let words = if is_ar(out_dev) {
                vec![
                    make_std(AR2_COND_HOOK) | addr(src(0)).wrapping_add(1),
                    addr(src(0)),
                    src(1),
                    0,
                ]
            } else {
                vec![src(0), src(1)]
            };
            c.dest.extend(words);
            c.i += 2;
        }
        ML_WRITE_WORD | TIMER | TEST_ALL | UNCOND_HOOK => copy(c, 2),
        TEST_SINGLE => {
            if in_dev == Device::Cb && out_dev != Device::Std && ((src(1) >> 16) & 0xf) > 0 {
                return ERR_TEST_SIZE;
            }
            copy(c, 2);
        }
        TEST_MULTI => {
            if in_dev == Device::Cb && out_dev != Device::Std && ((src(0) >> 24) & 0xf) > 0 {
                return ERR_TEST_SIZE;
            }
            copy(c, 2);
        }
        _ => {}
    }
    0
}

/// Fills count units of a size with a value, in the largest writes that fit (transSmash).
fn smash(dest: &mut Vec<u32>, size: u32, mut address: u32, value: u32, fillcount: u32) {
    if fillcount == 1 {
        dest.extend([make_std(size) | address, value]);
        return;
    }
    let mut bytes = i64::from(fillcount) << size;
    while bytes > 0 {
        let (s, v, n) = if address.is_multiple_of(4) {
            if bytes > 12 {
                let count = ((bytes - bytes % 4) / 4) as u32;
                dest.extend([
                    make_std(WRITE_WORD_MULTI) | address,
                    (count << 16) | 1,
                    makeword32(value, size),
                    0,
                ]);
                address = address.wrapping_add(count.wrapping_mul(4));
                bytes -= i64::from(count) * 4;
                continue;
            } else if bytes >= 4 {
                (SIZE_WORD, makeword32(value, size), 4)
            } else if bytes >= 2 {
                (SIZE_HALF, makehalf(value, size), 2)
            } else {
                (SIZE_BYTE, value, 1)
            }
        } else if address.is_multiple_of(2) && bytes >= 2 {
            (SIZE_HALF, makehalf(value, size), 2)
        } else {
            (SIZE_BYTE, value, 1)
        };
        dest.extend([make_std(s) | address, v]);
        address = address.wrapping_add(n);
        bytes -= i64::from(n);
    }
}

/// A multi-address write with a skip or value increment, line by line (transExplode).
fn explode(
    dest: &mut Vec<u32>,
    size: u32,
    mut address: u32,
    mut value: u32,
    fillcount: u32,
    skip: u32,
    increment: u32,
) {
    if skip == 1 && increment == 0 {
        smash(dest, size, address, value, fillcount);
        return;
    }
    if fillcount == 1 {
        dest.extend([make_std(size) | address, value]);
        return;
    }
    for _ in 0..fillcount {
        dest.extend([make_std(size) | address, value]);
        address = address.wrapping_add((1u32 << size).wrapping_mul(skip));
        value = value.wrapping_add(increment);
    }
}

fn max_to_std(c: &mut Ctx) -> u32 {
    let at0 = c.i;
    let out_dev = c.out_dev;
    let code = |c: &Ctx, k: usize| c.w(at0 + k);
    let mut ret = 0;
    if code(c, 0) == ARM_CMD_SPECIAL {
        if code(c, 1) == ARM_CMD_RESUME {
            c.i += 2;
            return 0;
        }
        let hi = hibyte32(code(c, 1));
        if (0x84..=0x85).contains(&hi) {
            if at0 + 3 >= c.len() {
                return ERR_INVALID_CODE;
            }
            let words = [
                make_std(WRITE_WORD_MULTI) | addr(code(c, 1)),
                (lobyte32(hihalf(code(c, 3))) << 16) | lohalf(code(c, 3)),
                code(c, 2),
                hibyte32(code(c, 3)),
            ];
            c.dest.extend(words);
            c.i += 4;
            return 0;
        }
        if at0 + 3 >= c.len() {
            return ERR_INVALID_CODE;
        }
        if (0x80..=0x83).contains(&hi) {
            let (w1, w2, w3) = (code(c, 1), code(c, 2), code(c, 3));
            explode(
                &mut c.dest,
                arm_size(w1),
                addr(w1),
                w2,
                lobyte32(hihalf(w3)),
                lohalf(w3),
                hibyte32(w3),
            );
            c.i += 4;
            return 0;
        }
        c.i += 2;
        return ERR_MA_WRITE_SIZE;
    }
    let w0 = code(c, 0);
    let w1 = code(c, 1);
    let mut kind = arm_type(w0);
    let subtype = arm_subtype(w0);
    let mut size = arm_size(w0);
    if kind == ARM_WRITE {
        match subtype {
            ARM_DIRECT => {
                let (count, value) = if size == SIZE_BYTE {
                    (w1 >> 8, lobyte32(w1))
                } else if size == SIZE_HALF {
                    (hihalf(w1), lohalf(w1))
                } else {
                    (0, w1)
                };
                if count > 0 {
                    smash(&mut c.dest, size, addr(w0), value, count);
                } else {
                    c.dest.extend([make_std(size) | addr(w0), value]);
                }
                c.i += 2;
            }
            ARM_POINTER => {
                let (offset, value);
                if size == SIZE_BYTE {
                    if out_dev == Device::Gs3 {
                        return ERR_PTR_SIZE;
                    }
                    offset = w1 >> 8;
                    value = lobyte32(w1);
                } else if size == SIZE_HALF {
                    offset = hihalf(w1);
                    value = lohalf(w1);
                } else {
                    offset = 0;
                    value = w1;
                }
                if out_dev == Device::Cb {
                    c.dest.extend([
                        make_std(POINTER_WRITE) | addr(w0),
                        value,
                        (size << 16) | 1,
                        offset,
                    ]);
                } else {
                    c.dest.extend([
                        make_std(POINTER_WRITE) | (w0 & 0xff_ffff),
                        w0 & 0x100_0000,
                        offset,
                        value,
                    ]);
                }
                c.i += 2;
            }
            ARM_INCREMENT => {
                let tmp = if is_ar(out_dev) {
                    (size << 1) + 1
                } else {
                    size << 1
                };
                c.dest.push(if size < SIZE_WORD {
                    make_std(INCREMENT_WRITE) | (tmp << 20) | (w1 & at(&VAL_MASK, size))
                } else {
                    make_std(INCREMENT_WRITE) | (tmp << 20)
                });
                c.dest.push(addr(w0));
                c.i += 2;
            }
            ARM_HOOK => {
                let before = if at0 >= 2 { c.w(at0 - 2) } else { 0 };
                if at0 > 0
                    && arm_type(before) == ARM_EQUAL
                    && arm_subtype(before) == ARM_SKIP_1
                    && addr(before) == addr(w0)
                {
                    let n = c.dest.len();
                    if n >= 2 {
                        c.dest[n - 2] = make_std(COND_HOOK) | addr(w0);
                    }
                } else {
                    c.dest
                        .extend([make_std(UNCOND_HOOK) | addr(w0), addr(w0) + 3]);
                }
                c.i += 2;
            }
            _ => {}
        }
        return ret;
    }
    // Tests
    if kind == ARM_LESS_SIGNED
        || kind == ARM_GREATER_SIGNED
        || subtype == ARM_SKIP_ALL_INV
        || (kind == ARM_AND && out_dev != Device::Cb)
    {
        ret = ERR_TEST_TYPE;
    }
    if size == SIZE_BYTE && out_dev != Device::Cb {
        ret = ERR_TEST_SIZE;
    }
    let mut trans = false;
    if size == SIZE_WORD {
        if kind == ARM_EQUAL {
            if at0 + 2 < c.len() {
                let w2 = code(c, 2);
                if arm_type(w2) == ARM_WRITE && arm_subtype(w2) == ARM_HOOK {
                    if out_dev == Device::Ar2 {
                        c.dest.extend([
                            make_std(AR2_COND_HOOK) | addr(w0).wrapping_add(1),
                            addr(w0),
                            addr(w1),
                            0,
                        ]);
                    } else {
                        c.dest.extend([make_std(COND_HOOK) | addr(w0), w1]);
                    }
                    trans = true;
                    c.i += 4;
                } else {
                    ret = ERR_TEST_SIZE;
                }
            } else {
                ret = ERR_INVALID_CODE;
            }
        } else {
            ret = ERR_TEST_SIZE;
        }
    }
    if ret == 0 && !trans {
        let address = addr(w0);
        let value = w1 & at(&VAL_MASK, size);
        if kind == ARM_AND {
            kind -= 2;
        } else if kind <= ARM_NOT_EQUAL {
            kind -= 1;
        } else {
            kind -= 3;
        }
        let mut skip = if subtype == ARM_SKIP_1 {
            2
        } else if subtype == ARM_SKIP_2 {
            4
        } else {
            c.len()
        };
        let out = c.dest.len();
        size = if size == SIZE_HALF { 0 } else { 1 };
        c.dest.extend([0, address | (kind << 28)]);
        c.i += 2;
        let first = c.dest.len();
        skip += c.i;
        while c.i < c.len() && c.i < skip {
            // Fixed: the original compares the same word with both markers, so a "resume" never ended the block.
            if c.w(c.i) == ARM_CMD_SPECIAL && c.w(c.i + 1) == ARM_CMD_RESUME {
                c.i += 2;
                break;
            }
            ret = max_to_std(c);
            if ret != 0 {
                break;
            }
        }
        let lines = ((c.dest.len() - first) >> 1) as u32;
        if lines == 1 {
            c.dest[out] = make_std(TEST_SINGLE) | address;
            c.dest[out + 1] = (kind << 20) | (size << 16) | value;
        } else {
            c.dest[out] = make_std(TEST_MULTI) | (size << 24) | lines.wrapping_shl(16) | value;
        }
    }
    ret
}

/// Translates a cheat's words from one device's commands to another's; the error number is 0 when it went well.
pub fn translate(code: &[u32], in_dev: Device, out_dev: Device) -> (Vec<u32>, u32) {
    if in_dev == out_dev {
        return (code.to_vec(), 0);
    }
    let mut c = Ctx {
        in_dev,
        out_dev,
        src: code,
        dest: Vec::new(),
        i: 0,
    };
    let step: fn(&mut Ctx) -> u32 = if in_dev == Device::Armax {
        max_to_std
    } else if out_dev == Device::Armax {
        std_to_max
    } else {
        other
    };
    let mut error = 0;
    while c.i < c.len() {
        error = step(&mut c);
        if error != 0 {
            break;
        }
    }
    (c.dest, error)
}
