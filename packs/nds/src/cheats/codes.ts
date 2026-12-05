// Nintendo DS cheat codes: Action Replay DS (which sites also list as "GameShark"), CodeBreaker DS (unencrypted) and
// raw codes, each read into one list of operations and written back out in any of the three. A code one device has
// and another cannot say is refused with its line, never approximated.
//
// Action Replay DS, as its handler runs them: 0/1/2 write 32/16/8 bits; 3-6 compare 32 bits and 7-A 16 bits (with
// a mask in the value's top half), each opening a block closed by D0 (or D1/D2, or the list's end); B loads the
// offset from memory, D3 sets it and DC adds to it; D4-DB work on the data register; E patches bytes; F copies.
// CodeBreaker DS (doc.kodewerx.org): 0/1/2 write 8/16/32 bits, 3 adds, 4 writes a run, 5 copies, 6 writes through a
// pointer, 7 does OR/AND/XOR, D tests memory (16 or 8 bits) and runs the next ZZ lines when it holds. Its game
// line (8000YYYY XXXXXXXX) and hooks (F) set up the device and are dropped; a list whose game line is 0000YYYY is
// encrypted, which Studio cannot read.
// Raw: CodeBreaker's writes and D tests, nothing else: what an address and a value say.

export type Size = 8 | 16 | 32;
/** memory TEST value */
export type Test = 'eq' | 'ne' | 'lt' | 'gt';
export type BitOp = 'or' | 'and' | 'xor';

export type Op = { line: number } & (
  | { k: 'write'; size: Size; addr: number; value: number }
  /** memory += value (wrapping). */
  | { k: 'add'; size: Size; addr: number; value: number }
  | { k: 'bits'; op: BitOp; size: Size; addr: number; value: number }
  | { k: 'copy'; dst: number; src: number; len: number }
  /** [[ptr] + offset] = value */
  | { k: 'pointer'; size: Size; ptr: number; offset: number; value: number }
  /** Runs body when (memory & ~mask) TEST value. */
  | { k: 'if'; size: Size; test: Test; addr: number; value: number; mask: number; body: Op[] }
);

export type DsFormat = 'ar' | 'cb' | 'raw';

export const FORMAT_NAMES: Record<DsFormat, string> = { ar: 'Action Replay DS', cb: 'CodeBreaker DS', raw: 'Raw' };

const LINE = /^\s*([0-9A-Fa-f]{8})[\s:]+([0-9A-Fa-f]{8})\s*$/;
const hex8 = (n: number) => (n >>> 0).toString(16).toUpperCase().padStart(8, '0');
const mask = (size: Size) => (size === 32 ? 0xffff_ffff : (1 << size) - 1);

export class CodeError extends Error {}
const fail = (line: number, text: string): never => { throw new CodeError(`Line ${line}: ${text}`); };

interface CodeLine { a: number; b: number; line: number }

/** The text in groups: runs of code lines, and the lines between them (titles, notes) kept as they are. */
function groups(text: string): Array<string | CodeLine[]> {
  const out: Array<string | CodeLine[]> = [];
  text.split(/\r?\n/).forEach((t, i) => {
    const m = LINE.exec(t);
    if (!m) { out.push(t); return; }
    const last = out[out.length - 1];
    const code = { a: parseInt(m[1], 16) >>> 0, b: parseInt(m[2], 16) >>> 0, line: i + 1 };
    if (Array.isArray(last)) { last.push(code); } else { out.push([code]); }
  });
  return out;
}

/** Converts a code list; titles and notes between codes stay. Throws CodeError naming the line it cannot convert. */
export function convertDs(text: string, from: DsFormat, to: DsFormat): string {
  if (from === to) { return text; }
  const out: string[] = [];
  let encrypted = false;
  for (const g of groups(text)) {
    if (typeof g === 'string') { out.push(g); continue; }
    let ops: Op[];
    if (from === 'cb') {
      const read = readCb(g, encrypted);
      encrypted = read.encrypted;
      ops = read.ops;
    } else {
      ops = from === 'ar' ? readAr(g) : readRaw(g);
    }
    out.push(...(to === 'ar' ? writeAr(ops) : writeCb(ops, to)));
  }
  return out.join('\n');
}

export function parseDs(text: string, from: DsFormat): Op[] {
  const ops: Op[] = [];
  let encrypted = false;
  for (const g of groups(text)) {
    if (typeof g === 'string') { continue; }
    if (from === 'cb') { const r = readCb(g, encrypted); encrypted = r.encrypted; ops.push(...r.ops); }
    else { ops.push(...(from === 'ar' ? readAr(g) : readRaw(g))); }
  }
  return ops;
}

// ---- Action Replay DS ----

type Offset = { kind: 'const'; value: number } | { kind: 'pointer'; ptr: number; plus: number } | { kind: 'unknown' };
type Data = { kind: 'const'; value: number } | { kind: 'load'; size: Size; addr: number; ops: Array<{ op: number; value: number }> } | { kind: 'unknown' };

const AR_D4: Record<number, BitOp | 'add'> = { 0: 'add', 1: 'or', 2: 'and', 3: 'xor' };

function readAr(lines: CodeLine[]): Op[] {
  const root: Op[] = [];
  const stack: Array<{ body: Op[]; offset: string; data: string }> = [];
  let offset = { kind: 'const', value: 0 } as Offset;
  let data = { kind: 'const', value: 0 } as Data;
  const body = () => (stack.length ? stack[stack.length - 1].body : root);
  const close = () => {
    const open = stack.pop()!;
    // What a block did to the offset or the data register only holds when it ran.
    if (JSON.stringify(offset) !== open.offset) { offset = { kind: 'unknown' }; }
    if (JSON.stringify(data) !== open.data) { data = { kind: 'unknown' }; }
  };
  const at = (field: number, line: number): number | { ptr: number; plus: number } => {
    if (offset.kind === 'const') { return (field + offset.value) >>> 0; }
    if (offset.kind === 'pointer') { return { ptr: offset.ptr, plus: (offset.plus + field) >>> 0 }; }
    return fail(line, 'the address depends on an offset that cannot be followed.');
  };
  const constAt = (field: number, line: number): number => {
    const a = at(field, line);
    return typeof a === 'number' ? a : fail(line, 'reading through a pointer here needs Action Replay.');
  };

  for (let i = 0; i < lines.length; i++) {
    const { a, b, line } = lines[i];
    const type = a >>> 28;
    const field = a & 0x0fff_ffff;
    if (type <= 2) {
      const size = ([32, 16, 8] as const)[type];
      const where = at(field, line);
      body().push(typeof where === 'number'
        ? { line, k: 'write', size, addr: where, value: b & mask(size) }
        : { line, k: 'pointer', size, ptr: where.ptr, offset: where.plus, value: b & mask(size) });
    } else if (type >= 3 && type <= 0xa) {
      let addr = a & 0x0fff_fffe;
      if (a & 1 || addr === 0) { addr = constAt(addr, line); }
      const size: Size = type <= 6 ? 32 : 16;
      const test = (['lt', 'gt', 'eq', 'ne'] as const)[(type - 3) % 4];
      const op: Op = size === 32
        ? { line, k: 'if', size, test, addr, value: b, mask: 0, body: [] }
        : { line, k: 'if', size, test, addr, value: b & 0xffff, mask: b >>> 16, body: [] };
      body().push(op);
      stack.push({ body: (op as { body: Op[] }).body, offset: JSON.stringify(offset), data: JSON.stringify(data) });
    } else if (type === 0xb) {
      const from = constAt(field, line);
      offset = { kind: 'pointer', ptr: from, plus: 0 };
    } else if (type === 0xe) {
      const start = constAt(field, line);
      const bytes: number[] = [];
      let j = i + 1;
      for (; bytes.length < b && j < lines.length; j++) {
        for (const w of [lines[j].a, lines[j].b]) { for (let k = 0; k < 4; k++) { bytes.push((w >>> (k * 8)) & 0xff); } }
      }
      if (bytes.length < b) { fail(line, `the E code needs ${b} bytes after it.`); }
      i = j - 1;
      for (let k = 0; k < b;) {
        const addr = start + k;
        if (addr % 4 === 0 && k + 4 <= b) {
          body().push({ line, k: 'write', size: 32, addr, value: (bytes[k] | bytes[k + 1] << 8 | bytes[k + 2] << 16 | bytes[k + 3] << 24) >>> 0 });
          k += 4;
        } else {
          body().push({ line, k: 'write', size: 8, addr, value: bytes[k] });
          k += 1;
        }
      }
    } else if (type === 0xf) {
      if (offset.kind !== 'const') { fail(line, 'the F code copies from an offset that cannot be followed.'); }
      body().push({ line, k: 'copy', dst: field, src: (offset as { value: number }).value, len: b });
    } else if (type === 0xc) {
      fail(line, `C${(a >>> 24 & 0xf).toString(16).toUpperCase()} codes (loops, counters, offsets from the code list) need Action Replay.`);
    } else {
      const sub = a >>> 24 & 0xf;
      if (sub === 0) { if (stack.length) { close(); } }
      else if (sub === 1 || sub === 2) {
        while (stack.length) { close(); }
        if (sub === 2) { offset = { kind: 'const', value: 0 }; data = { kind: 'const', value: 0 }; }
      } else if (sub === 3) { offset = { kind: 'const', value: b }; }
      else if (sub >= 0xc) {
        const was: Offset = offset;
        offset = was.kind === 'const' ? { kind: 'const', value: (was.value + b) >>> 0 }
          : was.kind === 'pointer' ? { kind: 'pointer', ptr: was.ptr, plus: (was.plus + b) >>> 0 } : was;
      } else if (sub === 4) {
        const op = a & 0xff;
        if (data.kind === 'const' && op <= 3) {
          const v: number = data.value;
          data = { kind: 'const', value: (op === 0 ? v + b : op === 1 ? v | b : op === 2 ? v & b : v ^ b) >>> 0 };
        } else if (data.kind === 'load' && op <= 3) { data.ops.push({ op, value: b }); }
        else { fail(line, 'this data register operation needs Action Replay.'); }
      } else if (sub === 5) { data = { kind: 'const', value: b }; }
      else if (sub >= 6 && sub <= 8) {
        const size = ([32, 16, 8] as const)[sub - 6];
        const addr = constAt(b, line);
        if (data.kind === 'const') {
          body().push({ line, k: 'write', size, addr, value: data.value & mask(size) });
        } else if (data.kind === 'load' && data.addr === addr && data.size === size && data.ops.length === 1) {
          const { op, value } = data.ops[0];
          const kind = AR_D4[op];
          body().push(kind === 'add'
            ? { line, k: 'add', size, addr, value: value & mask(size) }
            : { line, k: 'bits', op: kind, size, addr, value: value & mask(size) });
        } else { fail(line, 'this store from the data register needs Action Replay.'); }
        offset = offset.kind === 'const' ? { kind: 'const', value: offset.value + size / 8 } : offset;
      } else if (sub >= 9 && sub <= 0xb) {
        const size = ([32, 16, 8] as const)[sub - 9];
        data = { kind: 'load', size, addr: constAt(b, line), ops: [] };
      }
    }
  }
  return root;
}

function writeAr(ops: Op[]): string[] {
  const out: string[] = [];
  const code = (a: number, b: number) => out.push(`${hex8(a)} ${hex8(b)}`);
  const addr28 = (op: Op, addr: number) => (addr >>> 0 < 0x1000_0000 ? addr : fail(op.line, `Action Replay cannot reach ${hex8(addr)}.`));
  const sizeIndex = (size: Size) => ({ 32: 0, 16: 1, 8: 2 })[size];
  const emit = (list: Op[]) => {
    for (const op of list) {
      switch (op.k) {
        case 'write': code(sizeIndex(op.size) << 28 | addr28(op, op.addr), op.value); break;
        case 'add':
        case 'bits': {
          const d4 = op.k === 'add' ? 0 : { or: 1, and: 2, xor: 3 }[op.op];
          code(0xd900_0000 + (sizeIndex(op.size) << 24), op.addr);
          code(0xd400_0000 | d4, op.value);
          code(0xd600_0000 + (sizeIndex(op.size) << 24), op.addr);
          code(0xd300_0000, 0);
          break;
        }
        case 'copy': code(0xd300_0000, op.src); code(0xf000_0000 | addr28(op, op.dst), op.len); code(0xd300_0000, 0); break;
        case 'pointer':
          code(0xb000_0000 | addr28(op, op.ptr), 0);
          code(sizeIndex(op.size) << 28 | addr28(op, op.offset), op.value);
          code(0xd300_0000, 0);
          break;
        case 'if': {
          let { size, addr, value, mask: m } = op;
          if (size === 8) { // As 16 bits with the other byte masked off.
            m = addr & 1 ? 0x00ff : 0xff00; value = addr & 1 ? value << 8 : value; addr &= ~1; size = 16;
          }
          if (addr === 0 || addr & 1) { fail(op.line, `Action Replay cannot test ${hex8(addr)}.`); }
          const base = ({ lt: 0, gt: 1, eq: 2, ne: 3 } as const)[op.test];
          if (size === 32) {
            if (m) { fail(op.line, 'Action Replay has no masked 32-bit test.'); }
            code((3 + base) << 28 | addr28(op, addr), value);
          } else {
            code((7 + base) << 28 | addr28(op, addr), (m << 16 | value) >>> 0);
          }
          emit(op.body);
          code(0xd000_0000, 0);
        }
      }
    }
  };
  emit(ops);
  return out;
}

// ---- CodeBreaker DS and raw ----

const CB_TESTS: Test[] = ['eq', 'ne', 'lt', 'gt'];

function readCb(lines: CodeLine[], encryptedBefore: boolean): { ops: Op[]; encrypted: boolean } {
  let encrypted = encryptedBefore;
  const flat: CbItem[] = [];
  const add = (op: Op, lines = 1) => flat.push({ op, lines });
  for (let i = 0; i < lines.length; i++) {
    const { a, b, line } = lines[i];
    const type = a >>> 28;
    const addr = a & 0x0fff_ffff;
    // The game line: 8000YYYY (plain) or 0000YYYY (encrypted) and the game's id.
    if (a >>> 16 === 0x8000) { encrypted = false; continue; }
    if (a >>> 16 === 0 && b > 0xff) { encrypted = true; continue; }
    if (encrypted) { fail(line, 'this CodeBreaker DS list is encrypted (its game line starts 0000); Studio cannot decrypt CodeBreaker DS codes.'); }
    const next = () => (i + 1 < lines.length ? lines[++i] : fail(line, 'this code needs a second line.'));
    switch (type) {
      case 0: case 1: case 2: {
        const size = ([8, 16, 32] as const)[type];
        if (size !== 32 && b > mask(size)) { fail(line, `a ${size}-bit write with a ${hex8(b)} value.`); }
        add({ line, k: 'write', size, addr, value: b });
        break;
      }
      case 3: {
        if (a & 0x0800_0000) { add({ line, k: 'add', size: 32, addr: a & 0x07ff_ffff, value: b }); break; }
        const size: Size = (b >>> 16 & 0xf) ? 16 : 8;
        add({ line, k: 'add', size, addr, value: b & mask(size) });
        break;
      }
      case 4: {
        const t = b >>> 28;
        if (t > 2) { fail(line, `a slider of type ${t}.`); }
        const size = ([32, 16, 8] as const)[t];
        const count = b >>> 16 & 0xfff;
        const step = (b & 0xffff) * (size / 8);
        const { a: start, b: inc } = next();
        for (let k = 0; k < count; k++) {
          add({ line, k: 'write', size, addr: (addr + k * step) >>> 0, value: (start + k * inc) & mask(size) }, k === 0 ? 2 : 0);
        }
        break;
      }
      case 5: add({ line, k: 'copy', dst: addr, src: next().a, len: b }, 2); break;
      case 6: {
        const { a: offset, b: how } = next();
        if (how >>> 24 & 0xf) { fail(line, 'pointer codes with a test need CodeBreaker DS.'); }
        const bt = how >>> 28;
        if (bt > 2) { fail(line, `a pointer write of type ${bt}.`); }
        const size = ([8, 16, 32] as const)[bt];
        add({ line, k: 'pointer', size, ptr: addr, offset, value: b & mask(size) }, 2);
        break;
      }
      case 7: {
        const t = b >>> 20 & 0xf;
        if (t > 2) { fail(line, `a bitwise code of type ${t}.`); }
        const size: Size = (b >>> 16 & 0xf) ? 16 : 8;
        add({ line, k: 'bits', op: (['or', 'and', 'xor'] as const)[t], size, addr, value: b & mask(size) });
        break;
      }
      case 0xd: {
        const t = b >>> 20 & 0xf;
        if (t > 3) { fail(line, `a CodeBreaker DS test of type ${t}.`); }
        const size: Size = (b >>> 16 & 0xf) ? 8 : 16;
        const count = (b >>> 24) || 1;
        flat.push({ lines: 1, guards: count, op: { line, k: 'if', size, test: CB_TESTS[t], addr, value: b & mask(size), mask: 0, body: [] } });
        break;
      }
      case 0xf: continue; // The device's hook.
      case 0xa: fail(line, 'boot hook codes (A) run as the game starts and cannot be converted.'); break;
      default: fail(line, `CodeBreaker DS has no type ${type.toString(16).toUpperCase()} code.`);
    }
  }
  return { ops: nestCb(flat), encrypted };
}

type CbItem = { op: Op; lines: number; guards?: number };

/** Puts the code lines each D test guards into its body (counted in lines as written: a two-line code counts two). */
function nestCb(flat: CbItem[]): Op[] {
  const root: Op[] = [];
  const stack: Array<{ body: Op[]; left: number }> = [];
  for (const item of flat) {
    (stack.length ? stack[stack.length - 1].body : root).push(item.op);
    for (const s of stack) { s.left -= item.lines; }
    while (stack.length && stack[stack.length - 1].left <= 0) { stack.pop(); }
    if (item.guards) { stack.push({ body: (item.op as { body: Op[] }).body, left: item.guards }); }
  }
  return root;
}

function readRaw(lines: CodeLine[]): Op[] {
  for (const l of lines) {
    const type = l.a >>> 28;
    if (type > 2 && type !== 0xd) { fail(l.line, `raw codes write (0, 1, 2) and test (D); ${hex8(l.a)} is neither.`); }
    if (l.a >>> 16 === 0x8000) { fail(l.line, 'a CodeBreaker DS game line is not a raw code.'); }
  }
  return readCb(lines, false).ops;
}

function writeCb(ops: Op[], to: 'cb' | 'raw'): string[] {
  const device = to === 'cb' ? 'CodeBreaker DS' : 'Raw codes';
  const out: string[] = [];
  const code = (a: number, b: number) => out.push(`${hex8(a)} ${hex8(b)}`);
  const addr28 = (op: Op, addr: number) => (addr >>> 0 < 0x1000_0000 ? addr : fail(op.line, `${device} cannot reach ${hex8(addr)}.`));
  const needsCb = (op: Op, what: string) => { if (to === 'raw') { fail(op.line, `raw codes cannot say ${what}; convert to CodeBreaker DS or Action Replay DS.`); } };
  const emit = (list: Op[]) => {
    for (const op of list) {
      switch (op.k) {
        case 'write': code(({ 8: 0, 16: 1, 32: 2 })[op.size] << 28 | addr28(op, op.addr), op.value); break;
        case 'add':
          needsCb(op, 'an increment');
          if (op.size === 32) {
            if (op.addr >= 0x0800_0000) { fail(op.line, `CodeBreaker DS cannot add to ${hex8(op.addr)}.`); }
            code(0x3800_0000 | op.addr, op.value);
          } else {
            code(0x3000_0000 | addr28(op, op.addr), (op.size === 16 ? 0x1_0000 : 0) | op.value);
          }
          break;
        case 'bits':
          needsCb(op, 'OR, AND or XOR');
          if (op.size === 32) { fail(op.line, 'CodeBreaker DS has no 32-bit OR, AND or XOR.'); }
          code(0x7000_0000 | addr28(op, op.addr), ({ or: 0, and: 1, xor: 2 })[op.op] << 20 | (op.size === 16 ? 0x1_0000 : 0) | op.value);
          break;
        case 'copy': needsCb(op, 'a copy'); code(0x5000_0000 | addr28(op, op.dst), op.len); code(op.src, 0); break;
        case 'pointer':
          needsCb(op, 'a pointer write');
          code(0x6000_0000 | addr28(op, op.ptr), op.value);
          code(op.offset, ({ 8: 0, 16: 1, 32: 2 })[op.size] << 28);
          break;
        case 'if': {
          let { size, addr, value, mask: m } = op;
          // A test of one byte (the other masked off) is an 8-bit test.
          if (size === 16 && m === 0xff00) { size = 8; }
          else if (size === 16 && m === 0x00ff && (value & 0xff) === 0) { size = 8; addr += 1; value >>>= 8; }
          else if (m) { fail(op.line, `${device} cannot test with a mask.`); }
          if (size === 32) { fail(op.line, `${device} cannot test 32 bits.`); }
          const at = out.length;
          code(0, 0);
          emit(op.body);
          const count = out.length - at - 1;
          if (count === 0) { out.pop(); break; }
          if (count > 0xff) { fail(op.line, `${device} can guard at most 255 lines with a test.`); }
          out[at] = `${hex8(0xd000_0000 | addr28(op, addr))} ${hex8(count << 24 | CB_TESTS.indexOf(op.test) << 20 | (size === 8 ? 0x1_0000 : 0) | (value & mask(size)))}`;
        }
      }
    }
  };
  emit(ops);
  return out;
}

// ---- Telling them apart ----

/** How likely the text is each format: Action Replay's terminators and 32-bit 0 writes, CodeBreaker's game line
 *  and its own code types, raw for 32-bit 2 writes without them. With nothing to tell, Action Replay. */
export function detectDs(text: string): Record<DsFormat, number> {
  let ar = 0, cb = 0, plain = 0, codes = 0;
  for (const g of groups(text)) {
    if (typeof g === 'string') { continue; }
    for (const { a, b } of g) {
      codes++;
      const type = a >>> 28;
      if (a >>> 16 === 0x8000 || (a >>> 16 === 0 && b > 0xff)) { cb += 3; continue; }
      if (type === 0xd && (a & 0x00ff_ffff) === 0) { ar += 2; continue; }
      if (type === 0 && b > 0xff) { ar += 1; continue; }
      if (type === 2 && b > 0xff) { cb += 1; plain += 1; continue; }
      if ([0xb, 0xc, 0xe, 0x8, 0x9].includes(type)) { ar += 1; continue; }
      if ([0x4, 0x5, 0x7, 0xf].includes(type)) { cb += 0.5; ar += 0.5; continue; }
      if (type <= 2) { plain += 0.2; }
    }
  }
  if (!codes) { return { ar: 0, cb: 0, raw: 0 }; }
  if (ar > cb) { return { ar: 0.8, cb: 0.1, raw: 0 }; }
  if (cb > plain) { return { ar: 0.1, cb: 0.8, raw: 0.2 }; }
  if (cb > 0) { return { ar: 0.1, cb: 0.5, raw: 0.6 }; }
  // Nothing tells them apart (small writes only): most DS codes are Action Replay's.
  return { ar: 0.6, cb: 0.3, raw: 0.4 };
}

/** Raw codes writing `bytes` at `address` of the ARM9's bus ("arm9") or main RAM ("main-ram", from its start). */
export function rawWrite(space: string, address: number, bytes: Uint8Array): string[] | undefined {
  const base = space === 'main-ram' ? 0x0200_0000 + (address & 0x003f_ffff) : space === 'arm9' ? address >>> 0 : undefined;
  if (base === undefined || base >= 0x1000_0000) { return undefined; }
  const out: string[] = [];
  for (let i = 0; i < bytes.length;) {
    const at = base + i;
    if (at % 4 === 0 && i + 4 <= bytes.length) {
      out.push(`${hex8(0x2000_0000 | at)} ${hex8(bytes[i] | bytes[i + 1] << 8 | bytes[i + 2] << 16 | bytes[i + 3] << 24)}`);
      i += 4;
    } else if (at % 2 === 0 && i + 2 <= bytes.length) {
      out.push(`${hex8(0x1000_0000 | at)} ${hex8(bytes[i] | bytes[i + 1] << 8)}`);
      i += 2;
    } else {
      out.push(`${hex8(at)} ${hex8(bytes[i])}`);
      i += 1;
    }
  }
  return out;
}
