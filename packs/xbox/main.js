// Built from src/ by `npm run build:packs` in web/. Do not edit.

// ../packs/xbox/src/cheats/formats.ts
var LINE = /^\s*([0-9A-Fa-f]{8})[\s:]+([0-9A-Fa-f]{8})\s*$/;
var hex8 = (n) => (n >>> 0).toString(16).toUpperCase().padStart(8, "0");
var TYPES = new Set("01234567CDE");
function rawWrite(space, address, bytes) {
  if (space !== "x86" || address < 0 || address + bytes.length > 268435456) {
    return void 0;
  }
  const out = [];
  for (let i = 0; i < bytes.length; ) {
    const at = address + i;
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
function detectRaw(text) {
  const codes = text.split(/\r?\n/).map((l) => LINE.exec(l)).filter((m) => m !== null);
  if (!codes.length) {
    return 0;
  }
  const known = codes.filter((m) => TYPES.has(m[1][0].toUpperCase())).length;
  return known / codes.length;
}
var XBOX_CHEAT_FORMATS = [{
  id: "xbox.raw",
  console: "xbox",
  name: "Raw",
  description: "CodeBreaker's raw layout on the CPU's linear addresses: 0/1/2 write 8/16/32 bits, 3 increment, 4 slide, 5 copy, 6 pointer write, 7 bitwise, C every Nth frame, D and E conditions. Code Designer's patches compile to it.",
  raw: true,
  write: rawWrite,
  convert: (text) => text,
  detect: detectRaw
}];

// ../packs/xbox/src/main.ts
async function activate(api) {
  for (const format of XBOX_CHEAT_FORMATS) {
    api.cheats.registerFormat(format);
  }
}
export {
  activate
};
