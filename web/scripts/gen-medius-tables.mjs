// Generates src/contrib/network/mediusTables.ts from Code Designer's multiplayer server, which is where the SCERT
// and Medius definitions were worked out against real captures: its enums (ScertTypes.cs), buffer lengths
// (MediusConstants.cs) and message layouts (MediusStructSchemas.cs). With the SOCOM II packets folder too, it also
// writes src/contrib/network/socom2Catalog.ts: the game's DME messages and object classes (packets.json,
// objects.json).
//
//   node scripts/gen-medius-tables.mjs F:\Projects\CodeDesigner\CodeDesigner.Ps2.Multiplayer\Protocol F:\Projects\CodeDesigner\Mods\SOCOM2\packets
//
// The output is checked in; run this again when those files change.

import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = process.argv[2];
const socomDir = process.argv[3];
if (!dir) {
  console.error('usage: node scripts/gen-medius-tables.mjs <CodeDesigner.Ps2.Multiplayer/Protocol> [<Mods/SOCOM2/packets>]');
  process.exit(1);
}
const read = name => readFileSync(join(dir, name), 'utf8').replace(/\r\n/g, '\n');
const stripComments = text => text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/.*$/gm, '');

// ── Enums ────────────────────────────────────────────────────────────────────

/** Every `enum Name : type { ... }` as its members in declaration order (duplicates kept). */
function parseEnums(text) {
  const enums = {};
  const re = /enum\s+(\w+)(?:\s*:\s*\w+)?\s*\{([\s\S]*?)\n\}/g;
  for (const m of text.matchAll(re)) {
    const [, name, body] = m;
    const members = [];
    const values = {};
    let next = 0;
    for (const raw of stripComments(body).split(',')) {
      const item = raw.trim();
      if (!item) { continue; }
      const [member, expr] = item.split('=').map(s => s.trim());
      let value = next;
      if (expr !== undefined) { value = evaluate(expr, values); }
      values[member] = value;
      members.push([member, value]);
      next = value + 1;
    }
    enums[name] = members;
  }
  return enums;
}

function evaluate(expr, values) {
  const e = expr.replace(/\b(\w+)\b/g, (w) => (w in values ? String(values[w]) : w)).replace(/(\d+)u\b/gi, '$1');
  if (!/^[\d\sxa-fA-F<>|&()+\-~]+$/.test(e)) { throw new Error(`Cannot evaluate enum value "${expr}"`); }
  return Number(Function(`return (${e});`)());
}

const enums = parseEnums(read('ScertTypes.cs'));

/** value → display name: the first member declared for a value, without a leading "{EnumName}_". */
function names(enumName) {
  const out = {};
  for (const [member, value] of enums[enumName] ?? []) {
    const key = value >>> 0;
    if (key in out) { continue; }
    out[key] = member.startsWith(`${enumName}_`) ? member.slice(enumName.length + 1) : member;
  }
  return out;
}

// ── Constants ────────────────────────────────────────────────────────────────

const constants = {};
for (const m of read('MediusConstants.cs').matchAll(/const\s+int\s+(\w+)\s*=\s*([^;]+);/g)) {
  constants[m[1]] = Number.isNaN(Number(m[2])) ? constants[m[2].trim()] : Number(m[2]);
}

// ── Schemas ──────────────────────────────────────────────────────────────────

const schemaText = stripComments(read('MediusStructSchemas.cs'));

const appIds = {};
const appBlock = schemaText.match(/ApplicationIds\s*=\s*new[^{]*\{([\s\S]*?)\};/)[1];
for (const m of appBlock.matchAll(/\[(\d+)\]\s*=\s*"([^"]*)"/g)) { appIds[m[1]] = m[2]; }

const usedEnums = new Set();

function parseField(args) {
  // F("Name", Type, length, [typeof(Enum)] [EnumDict: ApplicationIds] [Optional: true])
  const m = args.match(/^"([^"]*)"\s*,\s*(\w+)\s*,\s*([\w.]+)(.*)$/s);
  if (!m) { throw new Error(`Cannot read field F(${args})`); }
  const [, name, type, lengthExpr, rest] = m;
  const length = /^\d+$/.test(lengthExpr) ? Number(lengthExpr) : constants[lengthExpr.replace(/^C\./, '')];
  if (length === undefined) { throw new Error(`Unknown length ${lengthExpr}`); }
  const field = { name, type: { UInt: 'uint', AsciiZ: 'asciiz', Bool: 'bool', Bytes: 'bytes' }[type], length };
  const en = rest.match(/typeof\((\w+)\)/);
  if (en) { field.enum = en[1]; usedEnums.add(en[1]); }
  if (/EnumDict:\s*ApplicationIds/.test(rest)) { field.enum = 'ApplicationIds'; }
  if (/Optional:\s*true/.test(rest)) { field.optional = true; }
  return field;
}

function parseSchemas(block) {
  const out = {};
  for (const m of block.matchAll(/\[(0x[0-9A-Fa-f]+)\]\s*=\s*S\(([\s\S]*?)\)\s*,?\s*(?=\[0x|$)/g)) {
    const fields = [...m[2].matchAll(/F\(((?:[^()]|\([^()]*\))*)\)/g)].map(f => parseField(f[1]));
    out[Number(m[1])] = fields;
  }
  return out;
}

const mediusBlock = schemaText.match(/BuildMedius\(\)\s*=>[^{]*\{([\s\S]*?)\n\s*\};/)[1];
const scertBlock = schemaText.match(/BuildScertPayloads\(\)\s*=>[^{]*\{([\s\S]*?)\n\s*\};/)[1];
const medius = parseSchemas(mediusBlock);
const scert = parseSchemas(scertBlock);

// ── Output ───────────────────────────────────────────────────────────────────

const messageEnums = ['RT_MSG_TYPE', 'NetMessageClass', 'MediusLobbyMessageId', 'MediusLobbyExtMessageId', 'MediusDmeMessageIds', 'DmeAppMessageId'];
const fieldEnums = [...usedEnums].sort();

const lit = v => JSON.stringify(v);
const table = obj => `{\n${Object.entries(obj).map(([k, v]) => `  ${k}: ${lit(v)},`).join('\n')}\n}`;
const fieldLine = f => {
  const parts = [`name: ${lit(f.name)}`, `type: ${lit(f.type)}`, `length: ${f.length}`];
  if (f.enum) { parts.push(`enum: ${lit(f.enum)}`); }
  if (f.optional) { parts.push('optional: true'); }
  return `{ ${parts.join(', ')} }`;
};
const schemas = obj => `{\n${Object.entries(obj).map(([k, fields]) =>
  `  0x${Number(k).toString(16).toUpperCase().padStart(4, '0')}: [\n${fields.map(f => `    ${fieldLine(f)},`).join('\n')}\n  ],`).join('\n')}\n}`;

let out = `// Generated by scripts/gen-medius-tables.mjs from Code Designer's multiplayer server
// (CodeDesigner.Ps2.Multiplayer/Protocol: ScertTypes.cs, MediusConstants.cs, MediusStructSchemas.cs). Do not edit;
// run the script again instead.

/** One field of a Medius or SCERT payload layout. */
export interface PayloadField {
  name: string;
  /** uint: little-endian, length bytes; asciiz: NUL-terminated text in length bytes; bool: nonzero; bytes: raw. */
  type: 'uint' | 'asciiz' | 'bool' | 'bytes';
  length: number;
  /** The table in ENUMS naming its values. */
  enum?: string;
  /** May be missing at the end of a shorter message. */
  optional?: boolean;
}

`;
for (const name of messageEnums) {
  out += `export const ${name}: Record<number, string> = ${table(names(name))};\n\n`;
}
out += `/** Value names for payload fields (signed values as their unsigned 32-bit form). */\nexport const ENUMS: Record<string, Record<number, string>> = {\n`;
out += `  ApplicationIds: ${table(appIds).replace(/\n/g, '\n  ')},\n`;
for (const name of fieldEnums) { out += `  ${name}: ${table(names(name)).replace(/\n/g, '\n  ')},\n`; }
out += `};\n\n`;
out += `/** Medius app message layouts after [class][type], keyed (type << 8) | class. */\nexport const MEDIUS_SCHEMAS: Record<number, PayloadField[]> = ${schemas(medius)};\n\n`;
out += `/** SCERT record payload layouts for records that are not app messages, keyed by record type. */\nexport const SCERT_SCHEMAS: Record<number, PayloadField[]> = ${schemas(scert)};\n`;

const target = fileURLToPath(new URL('../src/contrib/network/mediusTables.ts', import.meta.url));
writeFileSync(target, out);
console.log(`Wrote ${target}: ${Object.keys(medius).length} Medius and ${Object.keys(scert).length} SCERT layouts, ${fieldEnums.length} field enums.`);

// ── SOCOM II ─────────────────────────────────────────────────────────────────

if (socomDir) {
  const parseInt0 = v => (typeof v === 'number' ? v : /^0x/i.test(v) ? parseInt(v.slice(2), 16) : parseInt(v, 10));
  const packets = JSON.parse(readFileSync(join(socomDir, 'packets.json'), 'utf8')).packets;
  const objects = JSON.parse(readFileSync(join(socomDir, 'objects.json'), 'utf8')).classes;
  const messages = packets.map(p => ({
    id: parseInt0(p.id),
    name: p.name ?? `msg${parseInt0(p.id).toString(16).padStart(2, '0')}`,
    ...(typeof p.size === 'number' ? { size: p.size } : {}),
    ...(typeof p.minSize === 'number' ? { minSize: p.minSize } : {}),
    target: p.target ?? '',
    description: p.description ?? '',
    fields: (p.fields ?? []).map(f => ({ name: f.name ?? '?', offset: f.offset, type: f.type ?? 'hex', ...(typeof f.auto === 'string' ? { auto: f.auto } : {}) })),
  })).sort((a, b) => a.id - b.id);
  const classes = Object.entries(objects).map(([type, c]) => ({
    type: parseInt0(type),
    name: c.name ?? `Class${type}`,
    stateSize: c.stateSize ?? 0,
    fields: c.fields.map(f => ({ index: f.index, name: f.name ?? `f${f.index.toString(16).padStart(2, '0')}`, type: f.type ?? 'hex', size: f.size }))
      .sort((a, b) => a.index - b.index),
  })).sort((a, b) => a.type - b.type);
  const socom = `// Generated by scripts/gen-medius-tables.mjs from Code Designer's SOCOM II research (Mods/SOCOM2/packets:
// packets.json, objects.json). Do not edit; run the script again instead.

/** A field of a game message. Types: u8 s8 u16 s16 u32 s32 f32 vec3 str:N (fixed, NUL-padded), cstr, hex (the rest). */
export interface GameField { name: string; offset: number; type: string; /** A derived value, as "len(text)+6". */ auto?: string }
/** One SOCOM II message: [0x02][id][data] in a DME app payload. */
export interface GameMessage { id: number; name: string; size?: number; minSize?: number; target: string; description: string; fields: GameField[] }
/** A field of a DME object class, referred to on the wire by its index. */
export interface ObjectField { index: number; name: string; type: string; size: number }
/** A DME object class (SealState, GrenadeState...). */
export interface ObjectClass { type: number; name: string; stateSize: number; fields: ObjectField[] }

export const GAME_MESSAGES: GameMessage[] = ${JSON.stringify(messages, null, 2)};

export const OBJECT_CLASSES: ObjectClass[] = ${JSON.stringify(classes, null, 2)};
`;
  const socomTarget = fileURLToPath(new URL('../src/contrib/network/socom2Catalog.ts', import.meta.url));
  writeFileSync(socomTarget, socom);
  console.log(`Wrote ${socomTarget}: ${messages.length} messages, ${classes.length} object classes.`);
}
