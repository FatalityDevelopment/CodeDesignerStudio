// Built from src/ by `npm run build:packs` in web/. Do not edit.

// ../packs/nds/src/cheats/codes.ts
var LINE = /^\s*([0-9A-Fa-f]{8})[\s:]+([0-9A-Fa-f]{8})\s*$/;
var hex8 = (n) => (n >>> 0).toString(16).toUpperCase().padStart(8, "0");
var mask = (size) => size === 32 ? 4294967295 : (1 << size) - 1;
var CodeError = class extends Error {
};
var fail = (line, text) => {
  throw new CodeError(`Line ${line}: ${text}`);
};
function groups(text) {
  const out = [];
  text.split(/\r?\n/).forEach((t, i) => {
    const m = LINE.exec(t);
    if (!m) {
      out.push(t);
      return;
    }
    const last = out[out.length - 1];
    const code = { a: parseInt(m[1], 16) >>> 0, b: parseInt(m[2], 16) >>> 0, line: i + 1 };
    if (Array.isArray(last)) {
      last.push(code);
    } else {
      out.push([code]);
    }
  });
  return out;
}
function convertDs(text, from, to) {
  if (from === to) {
    return text;
  }
  const out = [];
  let encrypted = false;
  for (const g of groups(text)) {
    if (typeof g === "string") {
      out.push(g);
      continue;
    }
    let ops;
    if (from === "cb") {
      const read = readCb(g, encrypted);
      encrypted = read.encrypted;
      ops = read.ops;
    } else {
      ops = from === "ar" ? readAr(g) : readRaw(g);
    }
    out.push(...to === "ar" ? writeAr(ops) : writeCb(ops, to));
  }
  return out.join("\n");
}
var AR_D4 = { 0: "add", 1: "or", 2: "and", 3: "xor" };
function readAr(lines) {
  const root = [];
  const stack = [];
  let offset = { kind: "const", value: 0 };
  let data = { kind: "const", value: 0 };
  const body = () => stack.length ? stack[stack.length - 1].body : root;
  const close = () => {
    const open = stack.pop();
    if (JSON.stringify(offset) !== open.offset) {
      offset = { kind: "unknown" };
    }
    if (JSON.stringify(data) !== open.data) {
      data = { kind: "unknown" };
    }
  };
  const at = (field, line) => {
    if (offset.kind === "const") {
      return field + offset.value >>> 0;
    }
    if (offset.kind === "pointer") {
      return { ptr: offset.ptr, plus: offset.plus + field >>> 0 };
    }
    return fail(line, "the address depends on an offset that cannot be followed.");
  };
  const constAt = (field, line) => {
    const a = at(field, line);
    return typeof a === "number" ? a : fail(line, "reading through a pointer here needs Action Replay.");
  };
  for (let i = 0; i < lines.length; i++) {
    const { a, b, line } = lines[i];
    const type = a >>> 28;
    const field = a & 268435455;
    if (type <= 2) {
      const size = [32, 16, 8][type];
      const where = at(field, line);
      body().push(typeof where === "number" ? { line, k: "write", size, addr: where, value: b & mask(size) } : { line, k: "pointer", size, ptr: where.ptr, offset: where.plus, value: b & mask(size) });
    } else if (type >= 3 && type <= 10) {
      let addr = a & 268435454;
      if (a & 1 || addr === 0) {
        addr = constAt(addr, line);
      }
      const size = type <= 6 ? 32 : 16;
      const test = ["lt", "gt", "eq", "ne"][(type - 3) % 4];
      const op = size === 32 ? { line, k: "if", size, test, addr, value: b, mask: 0, body: [] } : { line, k: "if", size, test, addr, value: b & 65535, mask: b >>> 16, body: [] };
      body().push(op);
      stack.push({ body: op.body, offset: JSON.stringify(offset), data: JSON.stringify(data) });
    } else if (type === 11) {
      const from = constAt(field, line);
      offset = { kind: "pointer", ptr: from, plus: 0 };
    } else if (type === 14) {
      const start = constAt(field, line);
      const bytes = [];
      let j = i + 1;
      for (; bytes.length < b && j < lines.length; j++) {
        for (const w of [lines[j].a, lines[j].b]) {
          for (let k = 0; k < 4; k++) {
            bytes.push(w >>> k * 8 & 255);
          }
        }
      }
      if (bytes.length < b) {
        fail(line, `the E code needs ${b} bytes after it.`);
      }
      i = j - 1;
      for (let k = 0; k < b; ) {
        const addr = start + k;
        if (addr % 4 === 0 && k + 4 <= b) {
          body().push({ line, k: "write", size: 32, addr, value: (bytes[k] | bytes[k + 1] << 8 | bytes[k + 2] << 16 | bytes[k + 3] << 24) >>> 0 });
          k += 4;
        } else {
          body().push({ line, k: "write", size: 8, addr, value: bytes[k] });
          k += 1;
        }
      }
    } else if (type === 15) {
      if (offset.kind !== "const") {
        fail(line, "the F code copies from an offset that cannot be followed.");
      }
      body().push({ line, k: "copy", dst: field, src: offset.value, len: b });
    } else if (type === 12) {
      fail(line, `C${(a >>> 24 & 15).toString(16).toUpperCase()} codes (loops, counters, offsets from the code list) need Action Replay.`);
    } else {
      const sub = a >>> 24 & 15;
      if (sub === 0) {
        if (stack.length) {
          close();
        }
      } else if (sub === 1 || sub === 2) {
        while (stack.length) {
          close();
        }
        if (sub === 2) {
          offset = { kind: "const", value: 0 };
          data = { kind: "const", value: 0 };
        }
      } else if (sub === 3) {
        offset = { kind: "const", value: b };
      } else if (sub >= 12) {
        const was = offset;
        offset = was.kind === "const" ? { kind: "const", value: was.value + b >>> 0 } : was.kind === "pointer" ? { kind: "pointer", ptr: was.ptr, plus: was.plus + b >>> 0 } : was;
      } else if (sub === 4) {
        const op = a & 255;
        if (data.kind === "const" && op <= 3) {
          const v = data.value;
          data = { kind: "const", value: (op === 0 ? v + b : op === 1 ? v | b : op === 2 ? v & b : v ^ b) >>> 0 };
        } else if (data.kind === "load" && op <= 3) {
          data.ops.push({ op, value: b });
        } else {
          fail(line, "this data register operation needs Action Replay.");
        }
      } else if (sub === 5) {
        data = { kind: "const", value: b };
      } else if (sub >= 6 && sub <= 8) {
        const size = [32, 16, 8][sub - 6];
        const addr = constAt(b, line);
        if (data.kind === "const") {
          body().push({ line, k: "write", size, addr, value: data.value & mask(size) });
        } else if (data.kind === "load" && data.addr === addr && data.size === size && data.ops.length === 1) {
          const { op, value } = data.ops[0];
          const kind = AR_D4[op];
          body().push(kind === "add" ? { line, k: "add", size, addr, value: value & mask(size) } : { line, k: "bits", op: kind, size, addr, value: value & mask(size) });
        } else {
          fail(line, "this store from the data register needs Action Replay.");
        }
        offset = offset.kind === "const" ? { kind: "const", value: offset.value + size / 8 } : offset;
      } else if (sub >= 9 && sub <= 11) {
        const size = [32, 16, 8][sub - 9];
        data = { kind: "load", size, addr: constAt(b, line), ops: [] };
      }
    }
  }
  return root;
}
function writeAr(ops) {
  const out = [];
  const code = (a, b) => out.push(`${hex8(a)} ${hex8(b)}`);
  const addr28 = (op, addr) => addr >>> 0 < 268435456 ? addr : fail(op.line, `Action Replay cannot reach ${hex8(addr)}.`);
  const sizeIndex = (size) => ({ 32: 0, 16: 1, 8: 2 })[size];
  const emit = (list) => {
    for (const op of list) {
      switch (op.k) {
        case "write":
          code(sizeIndex(op.size) << 28 | addr28(op, op.addr), op.value);
          break;
        case "add":
        case "bits": {
          const d4 = op.k === "add" ? 0 : { or: 1, and: 2, xor: 3 }[op.op];
          code(3640655872 + (sizeIndex(op.size) << 24), op.addr);
          code(3556769792 | d4, op.value);
          code(3590324224 + (sizeIndex(op.size) << 24), op.addr);
          code(3539992576, 0);
          break;
        }
        case "copy":
          code(3539992576, op.src);
          code(4026531840 | addr28(op, op.dst), op.len);
          code(3539992576, 0);
          break;
        case "pointer":
          code(2952790016 | addr28(op, op.ptr), 0);
          code(sizeIndex(op.size) << 28 | addr28(op, op.offset), op.value);
          code(3539992576, 0);
          break;
        case "if": {
          let { size, addr, value, mask: m } = op;
          if (size === 8) {
            m = addr & 1 ? 255 : 65280;
            value = addr & 1 ? value << 8 : value;
            addr &= ~1;
            size = 16;
          }
          if (addr === 0 || addr & 1) {
            fail(op.line, `Action Replay cannot test ${hex8(addr)}.`);
          }
          const base = { lt: 0, gt: 1, eq: 2, ne: 3 }[op.test];
          if (size === 32) {
            if (m) {
              fail(op.line, "Action Replay has no masked 32-bit test.");
            }
            code(3 + base << 28 | addr28(op, addr), value);
          } else {
            code(7 + base << 28 | addr28(op, addr), (m << 16 | value) >>> 0);
          }
          emit(op.body);
          code(3489660928, 0);
        }
      }
    }
  };
  emit(ops);
  return out;
}
var CB_TESTS = ["eq", "ne", "lt", "gt"];
function readCb(lines, encryptedBefore) {
  let encrypted = encryptedBefore;
  const flat = [];
  const add = (op, lines2 = 1) => flat.push({ op, lines: lines2 });
  for (let i = 0; i < lines.length; i++) {
    const { a, b, line } = lines[i];
    const type = a >>> 28;
    const addr = a & 268435455;
    if (a >>> 16 === 32768) {
      encrypted = false;
      continue;
    }
    if (a >>> 16 === 0 && b > 255) {
      encrypted = true;
      continue;
    }
    if (encrypted) {
      fail(line, "this CodeBreaker DS list is encrypted (its game line starts 0000); Studio cannot decrypt CodeBreaker DS codes.");
    }
    const next = () => i + 1 < lines.length ? lines[++i] : fail(line, "this code needs a second line.");
    switch (type) {
      case 0:
      case 1:
      case 2: {
        const size = [8, 16, 32][type];
        if (size !== 32 && b > mask(size)) {
          fail(line, `a ${size}-bit write with a ${hex8(b)} value.`);
        }
        add({ line, k: "write", size, addr, value: b });
        break;
      }
      case 3: {
        if (a & 134217728) {
          add({ line, k: "add", size: 32, addr: a & 134217727, value: b });
          break;
        }
        const size = b >>> 16 & 15 ? 16 : 8;
        add({ line, k: "add", size, addr, value: b & mask(size) });
        break;
      }
      case 4: {
        const t = b >>> 28;
        if (t > 2) {
          fail(line, `a slider of type ${t}.`);
        }
        const size = [32, 16, 8][t];
        const count = b >>> 16 & 4095;
        const step = (b & 65535) * (size / 8);
        const { a: start, b: inc } = next();
        for (let k = 0; k < count; k++) {
          add({ line, k: "write", size, addr: addr + k * step >>> 0, value: start + k * inc & mask(size) }, k === 0 ? 2 : 0);
        }
        break;
      }
      case 5:
        add({ line, k: "copy", dst: addr, src: next().a, len: b }, 2);
        break;
      case 6: {
        const { a: offset, b: how } = next();
        if (how >>> 24 & 15) {
          fail(line, "pointer codes with a test need CodeBreaker DS.");
        }
        const bt = how >>> 28;
        if (bt > 2) {
          fail(line, `a pointer write of type ${bt}.`);
        }
        const size = [8, 16, 32][bt];
        add({ line, k: "pointer", size, ptr: addr, offset, value: b & mask(size) }, 2);
        break;
      }
      case 7: {
        const t = b >>> 20 & 15;
        if (t > 2) {
          fail(line, `a bitwise code of type ${t}.`);
        }
        const size = b >>> 16 & 15 ? 16 : 8;
        add({ line, k: "bits", op: ["or", "and", "xor"][t], size, addr, value: b & mask(size) });
        break;
      }
      case 13: {
        const t = b >>> 20 & 15;
        if (t > 3) {
          fail(line, `a CodeBreaker DS test of type ${t}.`);
        }
        const size = b >>> 16 & 15 ? 8 : 16;
        const count = b >>> 24 || 1;
        flat.push({ lines: 1, guards: count, op: { line, k: "if", size, test: CB_TESTS[t], addr, value: b & mask(size), mask: 0, body: [] } });
        break;
      }
      case 15:
        continue;
      // The device's hook.
      case 10:
        fail(line, "boot hook codes (A) run as the game starts and cannot be converted.");
        break;
      default:
        fail(line, `CodeBreaker DS has no type ${type.toString(16).toUpperCase()} code.`);
    }
  }
  return { ops: nestCb(flat), encrypted };
}
function nestCb(flat) {
  const root = [];
  const stack = [];
  for (const item of flat) {
    (stack.length ? stack[stack.length - 1].body : root).push(item.op);
    for (const s of stack) {
      s.left -= item.lines;
    }
    while (stack.length && stack[stack.length - 1].left <= 0) {
      stack.pop();
    }
    if (item.guards) {
      stack.push({ body: item.op.body, left: item.guards });
    }
  }
  return root;
}
function readRaw(lines) {
  for (const l of lines) {
    const type = l.a >>> 28;
    if (type > 2 && type !== 13) {
      fail(l.line, `raw codes write (0, 1, 2) and test (D); ${hex8(l.a)} is neither.`);
    }
    if (l.a >>> 16 === 32768) {
      fail(l.line, "a CodeBreaker DS game line is not a raw code.");
    }
  }
  return readCb(lines, false).ops;
}
function writeCb(ops, to) {
  const device = to === "cb" ? "CodeBreaker DS" : "Raw codes";
  const out = [];
  const code = (a, b) => out.push(`${hex8(a)} ${hex8(b)}`);
  const addr28 = (op, addr) => addr >>> 0 < 268435456 ? addr : fail(op.line, `${device} cannot reach ${hex8(addr)}.`);
  const needsCb = (op, what) => {
    if (to === "raw") {
      fail(op.line, `raw codes cannot say ${what}; convert to CodeBreaker DS or Action Replay DS.`);
    }
  };
  const emit = (list) => {
    for (const op of list) {
      switch (op.k) {
        case "write":
          code({ 8: 0, 16: 1, 32: 2 }[op.size] << 28 | addr28(op, op.addr), op.value);
          break;
        case "add":
          needsCb(op, "an increment");
          if (op.size === 32) {
            if (op.addr >= 134217728) {
              fail(op.line, `CodeBreaker DS cannot add to ${hex8(op.addr)}.`);
            }
            code(939524096 | op.addr, op.value);
          } else {
            code(805306368 | addr28(op, op.addr), (op.size === 16 ? 65536 : 0) | op.value);
          }
          break;
        case "bits":
          needsCb(op, "OR, AND or XOR");
          if (op.size === 32) {
            fail(op.line, "CodeBreaker DS has no 32-bit OR, AND or XOR.");
          }
          code(1879048192 | addr28(op, op.addr), { or: 0, and: 1, xor: 2 }[op.op] << 20 | (op.size === 16 ? 65536 : 0) | op.value);
          break;
        case "copy":
          needsCb(op, "a copy");
          code(1342177280 | addr28(op, op.dst), op.len);
          code(op.src, 0);
          break;
        case "pointer":
          needsCb(op, "a pointer write");
          code(1610612736 | addr28(op, op.ptr), op.value);
          code(op.offset, { 8: 0, 16: 1, 32: 2 }[op.size] << 28);
          break;
        case "if": {
          let { size, addr, value, mask: m } = op;
          if (size === 16 && m === 65280) {
            size = 8;
          } else if (size === 16 && m === 255 && (value & 255) === 0) {
            size = 8;
            addr += 1;
            value >>>= 8;
          } else if (m) {
            fail(op.line, `${device} cannot test with a mask.`);
          }
          if (size === 32) {
            fail(op.line, `${device} cannot test 32 bits.`);
          }
          const at = out.length;
          code(0, 0);
          emit(op.body);
          const count = out.length - at - 1;
          if (count === 0) {
            out.pop();
            break;
          }
          if (count > 255) {
            fail(op.line, `${device} can guard at most 255 lines with a test.`);
          }
          out[at] = `${hex8(3489660928 | addr28(op, addr))} ${hex8(count << 24 | CB_TESTS.indexOf(op.test) << 20 | (size === 8 ? 65536 : 0) | value & mask(size))}`;
        }
      }
    }
  };
  emit(ops);
  return out;
}
function detectDs(text) {
  let ar = 0, cb = 0, plain = 0, codes = 0;
  for (const g of groups(text)) {
    if (typeof g === "string") {
      continue;
    }
    for (const { a, b } of g) {
      codes++;
      const type = a >>> 28;
      if (a >>> 16 === 32768 || a >>> 16 === 0 && b > 255) {
        cb += 3;
        continue;
      }
      if (type === 13 && (a & 16777215) === 0) {
        ar += 2;
        continue;
      }
      if (type === 0 && b > 255) {
        ar += 1;
        continue;
      }
      if (type === 2 && b > 255) {
        cb += 1;
        plain += 1;
        continue;
      }
      if ([11, 12, 14, 8, 9].includes(type)) {
        ar += 1;
        continue;
      }
      if ([4, 5, 7, 15].includes(type)) {
        cb += 0.5;
        ar += 0.5;
        continue;
      }
      if (type <= 2) {
        plain += 0.2;
      }
    }
  }
  if (!codes) {
    return { ar: 0, cb: 0, raw: 0 };
  }
  if (ar > cb) {
    return { ar: 0.8, cb: 0.1, raw: 0 };
  }
  if (cb > plain) {
    return { ar: 0.1, cb: 0.8, raw: 0.2 };
  }
  if (cb > 0) {
    return { ar: 0.1, cb: 0.5, raw: 0.6 };
  }
  return { ar: 0.6, cb: 0.3, raw: 0.4 };
}
function rawWrite(space, address, bytes) {
  const base = space === "main-ram" ? 33554432 + (address & 4194303) : space === "arm9" ? address >>> 0 : void 0;
  if (base === void 0 || base >= 268435456) {
    return void 0;
  }
  const out = [];
  for (let i = 0; i < bytes.length; ) {
    const at = base + i;
    if (at % 4 === 0 && i + 4 <= bytes.length) {
      out.push(`${hex8(536870912 | at)} ${hex8(bytes[i] | bytes[i + 1] << 8 | bytes[i + 2] << 16 | bytes[i + 3] << 24)}`);
      i += 4;
    } else if (at % 2 === 0 && i + 2 <= bytes.length) {
      out.push(`${hex8(268435456 | at)} ${hex8(bytes[i] | bytes[i + 1] << 8)}`);
      i += 2;
    } else {
      out.push(`${hex8(at)} ${hex8(bytes[i])}`);
      i += 1;
    }
  }
  return out;
}

// ../packs/nds/src/cheats/formats.ts
var FORMATS = [
  { id: "raw", name: "Raw", description: "Plain writes (0 8-bit, 1 16-bit, 2 32-bit) and D tests, as CodeBreaker DS writes them, unencrypted." },
  { id: "ar", name: "Action Replay DS / GameShark", description: "Action Replay DS codes (0 32-bit, 1 16-bit, 2 8-bit, 3-A tests, B pointers, D2 ends). GameShark DS lists use the same codes." },
  { id: "cb", name: "CodeBreaker DS (unencrypted)", description: "CodeBreaker DS codes after a 8000YYYY game line. Encrypted lists (game line 0000YYYY) cannot be read." }
];
var formatOf = (id) => id.replace(/^nds\./, "");
var NDS_CHEAT_FORMATS = FORMATS.map((f) => ({
  id: `nds.${f.id}`,
  console: "nds",
  name: f.name,
  description: f.description,
  raw: f.id === "raw",
  write: f.id === "raw" ? rawWrite : void 0,
  convert: (text, toId) => convertDs(text, f.id, formatOf(toId)),
  detect: (text) => detectDs(text)[f.id]
}));

// ../packs/nds/src/main.ts
async function activate(api) {
  for (const format of NDS_CHEAT_FORMATS) {
    api.cheats.registerFormat(format);
  }
}
export {
  activate
};
