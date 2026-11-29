// Translating code types between devices: the "standard" family (Action Replay 1/2, CodeBreaker, GameShark 3 and
// plain raw codes, which differ in a few commands) and Action Replay MAX, whose commands are its own. Ported from
// omniconvert's translate.c (Pyriel; GPL-2.0-or-later). Three slips in the original are fixed, marked "Fixed:".

export const enum Device { AR1 = 0, AR2 = 1, ARMAX = 2, CB = 3, GS3 = 4, STD = 5 }

export const TRANSLATE_ERRORS: readonly string[] = [
  'Code contains a value increment larger than allowed by the target device.',
  'The target device does not support the copy bytes command.',
  'The target device does not support pointer writes with more than one offset.',
  'The target device does not allow 32-bit pointer writes with offsets.',
  'The target device does not allow offsets > 0xFFFF on 16-bit pointers.',
  'The target device does not allow offsets > 0xFFFFFF on 8-bit pointers.',
  'The target device does not support bitwise operations (type 7).',
  'The target device does not support timer codes.',
  'The target device does not support the all-off test command.',
  'The target device does not support the comparison specified by the test command.',
  'Single line fill codes are not handled yet.',
  'The target device does not support the size indicated in the pointer write.',
  'The target device does not support the comparison specified by the test command.',
  'The target device does not support the size specified by the test command.',
  'The target device does not support the size specified by the multi-address write.',
];
export const ERR_INVALID_CODE = 0xffff;
const ERR_VALUE_INCREMENT = 1;
const ERR_COPYBYTES = 2;
const ERR_EXCESS_OFFSETS = 3;
const ERR_OFFSET_VALUE_32 = 4;
const ERR_OFFSET_VALUE_16 = 5;
const ERR_OFFSET_VALUE_8 = 6;
const ERR_BITWISE = 7;
const ERR_TIMER = 8;
const ERR_ALL_OFF = 9;
const ERR_TEST_TYPE = 10;
const ERR_PTR_SIZE = 12;
const ERR_TEST_SIZE = 14;
const ERR_MA_WRITE_SIZE = 15;

/** An error number as text (transGetErrorText). */
export function translateError(err: number): string {
  return TRANSLATE_ERRORS[err - 1] ?? 'The code has an invalid number of 8-digit values, or could not be decrypted. Check the input.';
}

const u32 = (n: number) => n >>> 0;
const ADDR = (a: number) => a & 0x01ffffff;
const LOHALF = (a: number) => a & 0xffff;
const HIHALF = (a: number) => (a >>> 16) & 0xffff;
const LOBYTE32 = (a: number) => a & 0xff;
const HIBYTE32 = (a: number) => (a >>> 24) & 0xff;
const STD_CMD = (a: number) => (a >>> 28) & 0xf;
const ARM_TYPE = (a: number) => (a >>> 27) & 7;
const ARM_SUBTYPE = (a: number) => (a >>> 30) & 3;
const ARM_SIZE = (a: number) => (a >>> 25) & 3;
const MAKE_ARM = (type: number, subtype: number, size: number) => u32((subtype << 30) | (type << 27) | (size << 25));
const MAKE_STD = (cmd: number) => u32(cmd << 28);
const MAKEWORD32 = (v: number, size: number) => u32(size === 0 ? (v << 24) | (v << 16) | (v << 8) | v : (v << 16) | v);
const MAKEHALF = (v: number, size: number) => (size === 0 ? ((v << 8) | v) & 0xffff : v);

// Standard commands
const S = {
  WRITE_BYTE: 0, WRITE_HALF: 1, WRITE_WORD: 2, INCREMENT_WRITE: 3, WRITE_WORD_MULTI: 4, COPY_BYTES: 5, POINTER_WRITE: 6,
  BITWISE: 7, ML_TEST: 8, COND_HOOK: 9, ML_WRITE_WORD: 10, TIMER: 11, TEST_ALL: 12, TEST_SINGLE: 13, TEST_MULTI: 14,
  UNCOND_HOOK: 15,
} as const;
const AR2_COND_HOOK = S.ML_TEST;
const SIZE_BYTE = 0;
const SIZE_HALF = 1;
const SIZE_WORD = 2;
// AR MAX types and subtypes
const ARM_WRITE = 0;
const ARM_EQUAL = 1;
const ARM_NOT_EQUAL = 2;
const ARM_LESS_SIGNED = 3;
const ARM_GREATER_SIGNED = 4;
const ARM_LESS_UNSIGNED = 5;
const ARM_GREATER_UNSIGNED = 6;
const ARM_AND = 7;
const ARM_DIRECT = 0;
const ARM_POINTER = 1;
const ARM_INCREMENT = 2;
const ARM_HOOK = 3;
const ARM_SKIP_1 = 0;
const ARM_SKIP_2 = 1;
const ARM_SKIP_N = 2;
const ARM_SKIP_ALL_INV = 3;
const ARM_CMD_SPECIAL = 0;
const ARM_CMD_RESUME = 0x40000000;
const ARM_MAX_INCREMENT = 127;
const ARM_ENABLE_STD = 0x0003ff00;
const ARM_ENABLE_INT = 0x0002ff01;

const AR_SIZE = [SIZE_BYTE, SIZE_BYTE, SIZE_BYTE, SIZE_HALF, SIZE_HALF, SIZE_WORD, SIZE_WORD];
const STD_SIZE = [SIZE_BYTE, SIZE_BYTE, SIZE_HALF, SIZE_HALF, SIZE_WORD, SIZE_WORD, SIZE_WORD];
const STD_COMP_TO_ARM = [ARM_EQUAL, ARM_NOT_EQUAL, ARM_LESS_UNSIGNED, ARM_GREATER_UNSIGNED, ARM_AND, ARM_AND];
const VAL_MASK = [0xff, 0xffff, 0xffffffff];

interface Ctx { inDev: Device; outDev: Device; src: number[]; dest: number[]; i: number }

const isAr = (d: Device) => d === Device.AR1 || d === Device.AR2;

function stdToMax(c: Ctx): number {
  const { src: code, dest } = c;
  const at = c.i;
  const command = STD_CMD(code[at]);
  let ret = 0;
  switch (command) {
    case S.WRITE_BYTE: case S.WRITE_HALF: case S.WRITE_WORD:
      dest.push(MAKE_ARM(ARM_WRITE, ARM_DIRECT, command) | ADDR(code[at]), code[at + 1]);
      c.i += 2;
      break;
    case S.INCREMENT_WRITE: {
      let tmp = (code[at] >>> 20) & 7;
      let size: number;
      if (isAr(c.inDev)) { size = AR_SIZE[tmp]; tmp = tmp & 1 ? 0 : 1; } else { size = STD_SIZE[tmp]; tmp = tmp & 1 ? 1 : 0; }
      let value: number;
      let trans: number;
      if (size === SIZE_WORD) {
        trans = 4;
        if (at + 4 >= code.length) { ret = ERR_INVALID_CODE; break; }
        value = code[at + 2];
      } else {
        value = LOHALF(code[at]);
        trans = 2;
      }
      dest.push(u32(MAKE_ARM(ARM_WRITE, ARM_INCREMENT, size) | ADDR(code[at + 1])), tmp ? u32(~value + 1) : value);
      c.i += trans;
      break;
    }
    case S.WRITE_WORD_MULTI: {
      if (at + 4 > code.length) { ret = ERR_INVALID_CODE; break; }
      const increment = code[at + 3];
      if (increment > ARM_MAX_INCREMENT) { ret = ERR_VALUE_INCREMENT; break; }
      dest.push(ARM_CMD_SPECIAL, u32(MAKE_ARM(ARM_WRITE, 2, SIZE_WORD) | ADDR(code[at])), code[at + 2],
        u32(((increment & 0xff) << 24) | (HIHALF(code[at + 1]) << 16) | LOHALF(code[at + 1])));
      c.i += 4;
      break;
    }
    case S.COPY_BYTES:
      c.i += 4;
      ret = ERR_COPYBYTES;
      break;
    case S.POINTER_WRITE: {
      if (at + 4 > code.length) { ret = ERR_INVALID_CODE; break; }
      let size: number; let address: number; let value: number; let count: number; let offset: number;
      if (c.inDev === Device.CB) {
        size = HIHALF(code[at + 2]) & 3;
        address = ADDR(code[at]);
        value = u32(code[at + 1] & VAL_MASK[size]);
        count = LOHALF(code[at + 2]);
        offset = code[at + 3];
      } else {
        size = HIBYTE32(code[at]) & 0xf;
        if (size < 1 && c.inDev === Device.GS3) { size = 1; }
        // Fixed: the original reads `code & 0xFFFFFF + load offset`, masking with the sum.
        address = u32((code[at] & 0xffffff) + code[at + 1]);
        offset = code[at + 2];
        value = u32(code[at + 3] & (VAL_MASK[size] ?? 0xffffffff));
        count = 0;
      }
      c.i += 4;
      if (count > 1) { c.i += (count >> 1) << 1; ret = ERR_EXCESS_OFFSETS; break; }
      if (size === SIZE_WORD && offset > 0) { ret = ERR_OFFSET_VALUE_32; break; }
      if (size === SIZE_HALF && offset > 0xffff) { ret = ERR_OFFSET_VALUE_16; break; }
      if (size === SIZE_BYTE && offset > 0xffffff) { ret = ERR_OFFSET_VALUE_8; break; }
      dest.push(u32(MAKE_ARM(ARM_WRITE, ARM_POINTER, size) | address), u32((offset << 16) | value));
      break;
    }
    case S.BITWISE:
      c.i += 2;
      ret = ERR_BITWISE;
      break;
    case S.ML_TEST: {
      if (isAr(c.inDev)) {
        if (at + 4 > code.length) { return ERR_INVALID_CODE; }
        dest.push(u32(MAKE_ARM(ARM_EQUAL, ARM_SKIP_1, SIZE_WORD) | ADDR(code[at + 1])), code[at + 2],
          u32(MAKE_ARM(ARM_WRITE, ARM_HOOK, SIZE_WORD) | ADDR(code[at + 1])), ARM_ENABLE_STD);
        c.i += 4;
      } else {
        dest.push(u32(MAKE_ARM(ARM_EQUAL, ARM_SKIP_1, SIZE_HALF) | ADDR(code[at])), LOHALF(code[at + 1]));
        const hold = dest.length - 2;
        const skip = (HIHALF(code[at + 1]) << 1) + at + 2;
        c.i += 2;
        let lines = 0;
        while (c.i < code.length && c.i < skip) {
          ret = stdToMax(c);
          if (ret) { break; }
          lines++;
        }
        if (!ret && lines > 1) {
          if (lines === 2) {
            dest[hold] = u32(MAKE_ARM(ARM_EQUAL, ARM_SKIP_2, SIZE_HALF) | ADDR(dest[hold]));
          } else {
            dest[hold] = u32(MAKE_ARM(ARM_EQUAL, ARM_SKIP_N, SIZE_HALF) | ADDR(dest[hold]));
            dest.push(ARM_CMD_SPECIAL, ARM_CMD_RESUME);
          }
        }
      }
      break;
    }
    case S.COND_HOOK:
      dest.push(u32(MAKE_ARM(ARM_EQUAL, ARM_SKIP_1, SIZE_WORD) | ADDR(code[at])), code[at + 1],
        u32(MAKE_ARM(ARM_WRITE, ARM_HOOK, SIZE_WORD) | ADDR(code[at])), ARM_ENABLE_STD);
      c.i += 2;
      break;
    case S.ML_WRITE_WORD:
      dest.push(u32(MAKE_ARM(ARM_WRITE, ARM_DIRECT, SIZE_WORD) | ADDR(code[at])), code[at + 1]);
      c.i += 2;
      break;
    case S.TIMER: c.i += 2; ret = ERR_TIMER; break;
    case S.TEST_ALL: c.i += 2; ret = ERR_ALL_OFF; break;
    case S.TEST_SINGLE: {
      const tmp = (code[at + 1] >>> 20) & 7;
      if (tmp > 5 || tmp === 4) { ret = ERR_TEST_TYPE; break; }
      const size = c.inDev === Device.CB ? (HIHALF(code[at + 1]) & 1) ^ 1 : SIZE_HALF;
      dest.push(u32(MAKE_ARM(STD_COMP_TO_ARM[tmp], ARM_SKIP_1, size) | ADDR(code[at])), LOHALF(code[at + 1]));
      c.i += 2;
      break;
    }
    case S.TEST_MULTI: {
      const tmp = (code[at + 1] >>> 28) & 7;
      if (tmp > 5 || tmp === 4) { ret = ERR_TEST_TYPE; break; }
      const size = c.inDev === Device.CB ? (HIBYTE32(code[at]) & 1) ^ 1 : SIZE_HALF;
      let skip = c.inDev === Device.CB ? HIHALF(code[at]) & 0xff : HIHALF(code[at]) & 0xfff;
      const count = skip <= 2 ? skip - 1 : ARM_SKIP_N;
      dest.push(u32(MAKE_ARM(STD_COMP_TO_ARM[tmp], count & 3, size) | ADDR(code[at + 1])), LOHALF(code[at]));
      c.i += 2;
      if (skip > 2) {
        skip = (skip << 1) + c.i;
        while (c.i < code.length && c.i < skip) {
          ret = stdToMax(c);
          if (ret) { break; }
        }
        if (!ret) { dest.push(ARM_CMD_SPECIAL, ARM_CMD_RESUME); }
      }
      break;
    }
    case S.UNCOND_HOOK: {
      let address = ADDR(code[at]);
      let value = ARM_ENABLE_STD;
      if (address === 0x100008 || address === 0x100000 || address === 0x200000 || address === 0x200008) {
        if (code[at + 1] === 0x1fd || code[at + 1] === 0xe) { value = ARM_ENABLE_INT; } else { address = code[at + 1] & 0x1fffffc; }
      }
      dest.push(u32(MAKE_ARM(ARM_WRITE, ARM_HOOK, SIZE_WORD) | address), value);
      c.i += 2;
      break;
    }
    default: break;
  }
  return ret;
}

function other(c: Ctx): number {
  const { src, dest, inDev, outDev } = c;
  const at = c.i;
  const cmd = src[at] >>> 28;
  const copy = (n: number) => { for (let k = 0; k < n; k++) { dest.push(src[at + k]); } c.i += n; };
  switch (cmd) {
    case S.WRITE_BYTE: case S.WRITE_HALF: case S.WRITE_WORD: copy(2); break;
    case S.INCREMENT_WRITE: {
      let addr = src[at];
      let size: number;
      if (isAr(inDev)) {
        if (outDev === Device.CB || outDev === Device.GS3) { addr = u32(addr - 0x10000); } // zero-based widths
        size = (((addr >>> 20) & 7) - 1) & 0xff;
      } else {
        size = (addr >>> 20) & 7;
        if (isAr(outDev)) { addr = u32(addr + 0x10000); } // one-based widths
      }
      dest.push(addr, src[at + 1]);
      if (size > 3) {
        if (at + 2 >= src.length) { return ERR_INVALID_CODE; }
        dest.push(src[at + 2], src[at + 3]);
        c.i += 2;
      }
      c.i += 2;
      break;
    }
    case S.WRITE_WORD_MULTI:
      dest.push(src[at], src[at + 1]);
      if (at + 2 >= src.length) { return ERR_INVALID_CODE; }
      if (isAr(outDev) && src[at + 3] > 0) { return ERR_VALUE_INCREMENT; }
      dest.push(src[at + 2], src[at + 3]);
      c.i += 4;
      break;
    case S.COPY_BYTES:
      dest.push(src[at], src[at + 1]);
      if (at + 2 >= src.length) { return ERR_INVALID_CODE; }
      dest.push(src[at + 2], src[at + 3]);
      c.i += 4;
      break;
    case S.POINTER_WRITE:
      if (at + 2 >= src.length) { return ERR_INVALID_CODE; }
      if (outDev === Device.STD || inDev === Device.STD || (outDev !== Device.CB && inDev !== Device.CB)) { copy(4); return 0; }
      if (inDev === Device.CB) {
        if (LOHALF(src[at + 2]) > 1) { return ERR_EXCESS_OFFSETS; }
        const addr = ADDR(src[at]);
        const size = HIHALF(src[at + 2]);
        if (size === 0) { return ERR_PTR_SIZE; }
        dest.push(u32(MAKE_STD(S.POINTER_WRITE) | (size << 24) | (addr & 0xffffff)), addr & 0x1000000, src[at + 3], src[at + 1]);
      } else {
        let size = (src[at] >>> 24) & 3;
        if (size === 0 || size === 3) { size = 1; }
        dest.push(u32((src[at] & 0xf0ffffff) + src[at + 1]), src[at + 3], u32(1 | (size << 16)), src[at + 2]);
      }
      c.i += 4;
      break;
    case S.BITWISE:
      if (inDev === Device.CB || inDev === Device.STD) {
        if (outDev === Device.CB || outDev === Device.STD) { dest.push(src[at], src[at + 1]); } else { return ERR_BITWISE; }
      }
      c.i += 2;
      break;
    case S.ML_TEST:
      if (isAr(inDev)) {
        if (at + 2 >= src.length) { return ERR_INVALID_CODE; }
        if (outDev === Device.STD || isAr(outDev)) { copy(4); } else {
          dest.push(u32(MAKE_STD(S.COND_HOOK) | ADDR(src[at + 1])), src[at + 2]);
          c.i += 4;
        }
      } else if (inDev === Device.CB || inDev === Device.GS3) {
        if (outDev === Device.STD) { copy(2); } else { return ERR_TEST_TYPE; }
      } else {
        if (at + 2 >= src.length) { return ERR_INVALID_CODE; }
        if (src[at + 2] >>> 28 === 0) { // an AR hook code
          // Fixed: the original tests DEV_AR2 twice, leaving out AR1.
          if (isAr(outDev)) { copy(4); } else {
            dest.push(u32(MAKE_STD(S.COND_HOOK) | ADDR(src[at + 1])), src[at + 2]);
            c.i += 4;
          }
        } else if (isAr(outDev)) {
          return ERR_TEST_TYPE;
        } else {
          copy(2);
        }
      }
      break;
    case S.COND_HOOK:
      if (isAr(outDev)) {
        dest.push(u32(MAKE_STD(AR2_COND_HOOK) | (ADDR(src[at]) + 1)), ADDR(src[at]), src[at + 1], 0);
      } else {
        dest.push(src[at], src[at + 1]);
      }
      c.i += 2;
      break;
    case S.ML_WRITE_WORD: case S.TIMER: case S.TEST_ALL: case S.UNCOND_HOOK: copy(2); break;
    case S.TEST_SINGLE:
      if (inDev === Device.CB && outDev !== Device.STD && ((src[at + 1] >>> 16) & 0xf) > 0) { return ERR_TEST_SIZE; }
      copy(2);
      break;
    case S.TEST_MULTI:
      if (inDev === Device.CB && outDev !== Device.STD && ((src[at] >>> 24) & 0xf) > 0) { return ERR_TEST_SIZE; }
      copy(2);
      break;
    default: break;
  }
  return 0;
}

/** Fills count units of a size with a value, in the largest writes that fit (transSmash). */
function smash(dest: number[], size: number, address: number, value: number, fillcount: number): void {
  let bytes = fillcount << size;
  if (fillcount === 1) { dest.push(u32(MAKE_STD(size) | address), value); return; }
  const write = (s: number, v: number, n: number) => { dest.push(u32(MAKE_STD(s) | address), v); address += n; bytes -= n; };
  while (bytes > 0) {
    if (address % 4 === 0) {
      if (bytes > 12) {
        const count = (bytes - (bytes % 4)) / 4;
        dest.push(u32(MAKE_STD(S.WRITE_WORD_MULTI) | address), u32((count << 16) | 1), MAKEWORD32(value, size), 0);
        address += count * 4;
        bytes -= count * 4;
      } else if (bytes >= 4) { write(SIZE_WORD, MAKEWORD32(value, size), 4); }
      else if (bytes >= 2) { write(SIZE_HALF, MAKEHALF(value, size), 2); }
      else { write(SIZE_BYTE, value, 1); }
    } else if (address % 2 === 0) {
      if (bytes >= 2) { write(SIZE_HALF, MAKEHALF(value, size), 2); } else { write(SIZE_BYTE, value, 1); }
    } else {
      write(SIZE_BYTE, value, 1);
    }
  }
}

/** A multi-address write with a skip or value increment, line by line (transExplode). */
function explode(dest: number[], size: number, address: number, value: number, fillcount: number, skip: number, increment: number): void {
  if (skip === 1 && increment === 0) { smash(dest, size, address, value, fillcount); return; }
  if (fillcount === 1) { dest.push(u32(MAKE_STD(size) | address), value); return; }
  while (fillcount--) {
    dest.push(u32(MAKE_STD(size) | address), value);
    address = u32(address + (1 << size) * skip);
    value = u32(value + increment);
  }
}

function maxToStd(c: Ctx): number {
  const { src: code, dest, outDev } = c;
  const at = c.i;
  let ret = 0;
  if (code[at] === ARM_CMD_SPECIAL) {
    if (code[at + 1] === ARM_CMD_RESUME) { c.i += 2; return 0; }
    const hi = HIBYTE32(code[at + 1]);
    if (hi >= 0x84 && hi <= 0x85) {
      if (at + 3 >= code.length) { return ERR_INVALID_CODE; }
      dest.push(u32(MAKE_STD(S.WRITE_WORD_MULTI) | ADDR(code[at + 1])), u32((LOBYTE32(HIHALF(code[at + 3])) << 16) | LOHALF(code[at + 3])),
        code[at + 2], HIBYTE32(code[at + 3]));
      c.i += 4;
      return 0;
    }
    if (at + 3 >= code.length) { return ERR_INVALID_CODE; }
    if (hi >= 0x80 && hi <= 0x83) {
      explode(dest, ARM_SIZE(code[at + 1]), ADDR(code[at + 1]), code[at + 2], LOBYTE32(HIHALF(code[at + 3])), LOHALF(code[at + 3]), HIBYTE32(code[at + 3]));
      c.i += 4;
      return 0;
    }
    c.i += 2;
    return ERR_MA_WRITE_SIZE;
  }
  let type = ARM_TYPE(code[at]);
  const subtype = ARM_SUBTYPE(code[at]);
  let size = ARM_SIZE(code[at]);
  if (type === ARM_WRITE) {
    switch (subtype) {
      case ARM_DIRECT: {
        let count: number; let value: number;
        if (size === SIZE_BYTE) { count = code[at + 1] >>> 8; value = LOBYTE32(code[at + 1]); }
        else if (size === SIZE_HALF) { count = HIHALF(code[at + 1]); value = LOHALF(code[at + 1]); }
        else { count = 0; value = code[at + 1]; }
        if (count > 0) { smash(dest, size, ADDR(code[at]), value, count); }
        else { dest.push(u32(MAKE_STD(size) | ADDR(code[at])), value); }
        c.i += 2;
        break;
      }
      case ARM_POINTER: {
        let offset: number; let value: number;
        if (size === SIZE_BYTE) {
          if (outDev === Device.GS3) { ret = ERR_PTR_SIZE; break; }
          offset = code[at + 1] >>> 8; value = LOBYTE32(code[at + 1]);
        } else if (size === SIZE_HALF) { offset = HIHALF(code[at + 1]); value = LOHALF(code[at + 1]); }
        else { offset = 0; value = code[at + 1]; }
        if (outDev === Device.CB) {
          dest.push(u32(MAKE_STD(S.POINTER_WRITE) | ADDR(code[at])), value, u32((size << 16) | 1), offset);
        } else {
          dest.push(u32(MAKE_STD(S.POINTER_WRITE) | (code[at] & 0xffffff)), code[at] & 0x1000000, offset, value);
        }
        c.i += 2;
        break;
      }
      case ARM_INCREMENT: {
        const tmp = isAr(outDev) ? (size << 1) + 1 : size << 1;
        dest.push(size < SIZE_WORD
          ? u32(MAKE_STD(S.INCREMENT_WRITE) | (tmp << 20) | (code[at + 1] & VAL_MASK[size]))
          : u32(MAKE_STD(S.INCREMENT_WRITE) | (tmp << 20)));
        dest.push(ADDR(code[at]));
        c.i += 2;
        break;
      }
      case ARM_HOOK:
        if (at > 0 && ARM_TYPE(code[at - 2]) === ARM_EQUAL && ARM_SUBTYPE(code[at - 2]) === ARM_SKIP_1 && ADDR(code[at - 2]) === ADDR(code[at])) {
          dest[dest.length - 2] = u32(MAKE_STD(S.COND_HOOK) | ADDR(code[at]));
        } else {
          dest.push(u32(MAKE_STD(S.UNCOND_HOOK) | ADDR(code[at])), ADDR(code[at]) + 3);
        }
        c.i += 2;
        break;
      default: break;
    }
    return ret;
  }
  // Tests
  if (type === ARM_LESS_SIGNED || type === ARM_GREATER_SIGNED || subtype === ARM_SKIP_ALL_INV || (type === ARM_AND && outDev !== Device.CB)) {
    ret = ERR_TEST_TYPE;
  }
  if (size === SIZE_BYTE && outDev !== Device.CB) { ret = ERR_TEST_SIZE; }
  let trans = false;
  if (size === SIZE_WORD) {
    if (type === ARM_EQUAL) {
      if (at + 2 < code.length) {
        if (ARM_TYPE(code[at + 2]) === ARM_WRITE && ARM_SUBTYPE(code[at + 2]) === ARM_HOOK) {
          if (outDev === Device.AR2) {
            dest.push(u32(MAKE_STD(AR2_COND_HOOK) | (ADDR(code[at]) + 1)), ADDR(code[at]), ADDR(code[at + 1]), 0);
          } else {
            dest.push(u32(MAKE_STD(S.COND_HOOK) | ADDR(code[at])), code[at + 1]);
          }
          trans = true;
          c.i += 4;
        } else { ret = ERR_TEST_SIZE; }
      } else { ret = ERR_INVALID_CODE; }
    } else { ret = ERR_TEST_SIZE; }
  }
  if (!ret && !trans) {
    const address = ADDR(code[at]);
    const value = u32(code[at + 1] & VAL_MASK[size]);
    if (type === ARM_AND) { type -= 2; } else if (type <= ARM_NOT_EQUAL) { type--; } else { type -= 3; }
    let skip = subtype === ARM_SKIP_1 ? 2 : subtype === ARM_SKIP_2 ? 4 : code.length;
    const out = dest.length;
    size = size === SIZE_HALF ? 0 : 1;
    dest.push(0, u32(address | (type << 28)));
    c.i += 2;
    const first = dest.length;
    skip += c.i;
    while (c.i < code.length && c.i < skip) {
      // Fixed: the original compares the same word with both markers, so a "resume" never ended the block.
      if (code[c.i] === ARM_CMD_SPECIAL && code[c.i + 1] === ARM_CMD_RESUME) { c.i += 2; break; }
      ret = maxToStd(c);
      if (ret) { break; }
    }
    const lines = (dest.length - first) >> 1;
    if (lines === 1) {
      dest[out] = u32(MAKE_STD(S.TEST_SINGLE) | address);
      dest[out + 1] = u32((type << 20) | (size << 16) | value);
    } else {
      dest[out] = u32(MAKE_STD(S.TEST_MULTI) | (size << 24) | (lines << 16) | value);
    }
  }
  return ret;
}

/** Translates a cheat's words from one device's commands to another's; 0, or an error number. */
export function translate(code: number[], inDev: Device, outDev: Device): { code: number[]; error: number } {
  if (inDev === outDev) { return { code, error: 0 }; }
  const c: Ctx = { inDev, outDev, src: code, dest: [], i: 0 };
  const step = inDev === Device.ARMAX ? maxToStd : outDev === Device.ARMAX ? stdToMax : other;
  let error = 0;
  while (c.i < code.length) {
    error = step(c);
    if (error) { break; }
  }
  return { code: c.dest.map(u32), error };
}
