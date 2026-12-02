// What the Packet Viewer's composer builds packets from: every message the dissector knows (SCERT records, Medius
// Lobby / LobbyExt / MGCL messages, DME messages and SOCOM II's game messages), each with its fields, encoded the
// way Code Designer's MessageCatalog.cs encodes them; and editing a captured frame to carry one, with the IPv4,
// TCP and UDP lengths and checksums made right again (FrameBuilder.cs).

import { mediusTypeName } from './dissect';
import { ENUMS, MEDIUS_SCHEMAS, MediusDmeMessageIds, MediusLobbyExtMessageId, MediusLobbyMessageId, RT_MSG_TYPE, SCERT_SCHEMAS, type PayloadField } from './mediusTables';
import { encrypt } from './rc4';
import { GAME_MESSAGES } from './socom2Catalog';
import { DME_ABOUT, mediusAbout, scertAbout } from './explain';

/** A field of a message: uint, int, bool, f32, vec3, string (fixed, NUL-padded), bytes (fixed), cstr or hex (the rest). */
export interface CatalogField {
  name: string;
  type: string;
  offset: number;
  length: number;
  /** Named values ("MediusSuccess (0)"). */
  options?: string[];
  /** A derived value ("len(text)+6"), filled when left empty. */
  auto?: string;
  optional?: boolean;
}

export type Protocol = 'Game' | 'DME' | 'Lobby' | 'LobbyExt' | 'MGCL' | 'SCERT';
export const PROTOCOLS: Protocol[] = ['Game', 'DME', 'Lobby', 'LobbyExt', 'MGCL', 'SCERT'];

export interface CatalogEntry {
  protocol: Protocol;
  /** The app message class byte (unused for SCERT). */
  cls: number;
  id: number;
  name: string;
  description: string;
  /** A fixed size, when the message has one. */
  size?: number;
  fields: CatalogField[];
}

/** SCERT records that carry an app message: the composer's wrapper choices. */
export const APP_RECORDS: Array<{ id: number; name: string }> = [
  { id: 0x0b, name: 'CLIENT_APP_TOSERVER' },
  { id: 0x0a, name: 'SERVER_APP' },
  { id: 0x02, name: 'CLIENT_APP_BROADCAST' },
  { id: 0x03, name: 'CLIENT_APP_SINGLE' },
  { id: 0x04, name: 'CLIENT_APP_LIST' },
  { id: 0x0c, name: 'UDP_APP' },
];

function fromSchema(schema: PayloadField[] | undefined): CatalogField[] {
  let off = 0;
  return (schema ?? []).map(f => {
    const values = f.enum ? ENUMS[f.enum] : undefined;
    const field: CatalogField = {
      name: f.name, offset: off, length: f.length, optional: f.optional,
      type: f.type === 'asciiz' ? 'string' : f.type,
      options: values ? Object.entries(values).map(([v, n]) => `${n} (${Number(v) > 0x7fffffff ? Number(v) - 2 ** 32 : v})`) : undefined,
    };
    off += f.length;
    return field;
  });
}

const gameType = (t: string) => (/^u(8|16|32)$/.test(t) ? 'uint' : /^s(8|16|32)$/.test(t) ? 'int' : t.startsWith('str:') ? 'string' : t);
const gameWidth = (t: string) => ({ u8: 1, s8: 1, u16: 2, s16: 2, u32: 4, s32: 4, f32: 4, vec3: 12 } as Record<string, number>)[t] ?? (t.startsWith('str:') ? Number(t.slice(4)) : 0);

const DME_FIELDS: Record<number, CatalogField[]> = {
  0x00: [{ name: 'Version', type: 'string', offset: 0, length: 16 }],
  0x01: [
    { name: 'Time Of Send', type: 'uint', offset: 0, length: 4 }, { name: 'Ping Instance', type: 'uint', offset: 4, length: 1 },
    { name: 'Request Echo', type: 'bool', offset: 5, length: 1 }, { name: 'Padding', type: 'bytes', offset: 6, length: 2 },
  ],
  0x03: [{ name: 'Class', type: 'uint', offset: 0, length: 1 }, { name: 'Field Count', type: 'uint', offset: 1, length: 1 }, { name: 'Object Id', type: 'uint', offset: 2, length: 2 }],
  0x04: [
    { name: 'Owner', type: 'uint', offset: 0, length: 1 }, { name: 'Class', type: 'uint', offset: 1, length: 1 },
    { name: 'Reserved', type: 'bytes', offset: 2, length: 2 }, { name: 'Two', type: 'uint', offset: 4, length: 4 },
    { name: 'Object Id', type: 'uint', offset: 8, length: 4 }, { name: 'Stamp', type: 'uint', offset: 12, length: 4 },
    { name: 'Zero', type: 'uint', offset: 16, length: 4 }, { name: 'Object Name', type: 'string', offset: 20, length: 16 },
  ],
  0x0a: [{ name: 'Object Id', type: 'uint', offset: 0, length: 2 }],
};
const DME_NOTES: Record<number, string> = {
  0x03: 'Then Field Count × [field index:1][value] in Payload (sizes from the object class).',
  0x04: 'Then every field of the class in index order in Payload.',
};

function idsOf(table: Record<number, string>): number[] {
  return Object.keys(table).map(Number).sort((a, b) => a - b);
}

let catalog: CatalogEntry[] | null = null;

/** Every message the composer can build. */
export function messageCatalog(): CatalogEntry[] {
  if (catalog) { return catalog; }
  const list: CatalogEntry[] = [];
  for (const id of idsOf(RT_MSG_TYPE)) {
    list.push({ protocol: 'SCERT', cls: 0, id, name: RT_MSG_TYPE[id], description: scertAbout(RT_MSG_TYPE[id]) ?? '', fields: fromSchema(SCERT_SCHEMAS[id]) });
  }
  const medius = (protocol: Protocol, cls: number, table: Record<number, string>) => {
    for (const id of idsOf(table)) {
      const name = mediusTypeName(cls, id);
      list.push({ protocol, cls, id, name, description: mediusAbout(name) ?? '', fields: fromSchema(MEDIUS_SCHEMAS[(id << 8) | cls]) });
    }
  };
  medius('Lobby', 1, MediusLobbyMessageId);
  medius('LobbyExt', 4, MediusLobbyExtMessageId);
  medius('MGCL', 0, MediusDmeMessageIds);
  for (const [id, name] of [[0x00, 'ServerVersion'], [0x01, 'Ping'], [0x03, 'ObjectUpdate'], [0x04, 'ObjectCreate'], [0x05, 'EndOfBatch'], [0x0a, 'ObjectDestroy']] as const) {
    list.push({ protocol: 'DME', cls: 0, id, name, description: [DME_ABOUT[name], DME_NOTES[id]].filter(Boolean).join(' '), fields: DME_FIELDS[id] ?? [] });
  }
  for (const m of GAME_MESSAGES) {
    list.push({
      protocol: 'Game', cls: 2, id: m.id, name: m.name, description: m.description, size: m.size,
      fields: m.fields.map(f => ({ name: f.name, type: gameType(f.type), offset: f.offset, length: gameWidth(f.type), auto: f.auto })),
    });
  }
  catalog = list;
  return list;
}

// ── Encoding ─────────────────────────────────────────────────────────────────

/** Bytes typed as hex (spaces, commas and 0x prefixes allowed). */
export function parseHex(text: string): Uint8Array {
  const clean = text.split(/[\s,]+/).filter(Boolean).map(p => p.replace(/^0x/i, '')).join('');
  if (clean.length % 2 || /[^0-9a-f]/i.test(clean)) { throw new Error(`"${text.trim().slice(0, 40)}" is not hex bytes.`); }
  return Uint8Array.from({ length: clean.length / 2 }, (_, i) => parseInt(clean.substr(i * 2, 2), 16));
}

/** A whole number typed as decimal or 0x hex, negative allowed. */
export function parseInteger(text: string): bigint {
  const t = text.trim();
  const neg = t.startsWith('-');
  const body = neg ? t.slice(1) : t;
  if (!/^(0x[0-9a-f]+|\d+)$/i.test(body)) { throw new Error(`"${t}" is not a number.`); }
  const v = BigInt(body);
  return neg ? -v : v;
}

const latin1 = (text: string) => Uint8Array.from(text, c => c.charCodeAt(0) & 0xff);
const unquote = (s: string) => (s.length >= 2 && s.startsWith('"') && s.endsWith('"') ? s.slice(1, -1) : s);

function le(v: bigint, width: number): Uint8Array {
  const out = new Uint8Array(width);
  for (let i = 0; i < width; i++) { out[i] = Number((v >> BigInt(8 * i)) & 0xffn); }
  return out;
}

function encodeValue(f: CatalogField, raw: string): Uint8Array {
  let v = raw.trim();
  switch (f.type) {
    case 'bool':
      return le(/^(true|yes)$/i.test(v) ? 1n : /^(false|no)$/i.test(v) ? 0n : parseInteger(v), f.length);
    case 'uint':
    case 'int': {
      // An option's name or its "Name (value)" text means its value.
      const hit = f.options?.find(o => o === v || o.startsWith(`${v} (`) || o.endsWith(`(${v})`));
      if (hit) { v = hit.slice(hit.lastIndexOf('(') + 1, -1); }
      return le(parseInteger(v), f.length);
    }
    case 'string': {
      const out = new Uint8Array(f.length);
      out.set(latin1(unquote(v)).subarray(0, Math.max(f.length - 1, 0)));
      return out;
    }
    case 'cstr':
      return Uint8Array.from([...latin1(unquote(v)), 0]);
    case 'hex':
      return parseHex(v);
    case 'bytes':
      try { return parseHex(v); } catch { return latin1(v); }
    case 'f32':
    case 'vec3': {
      const parts = v.replace(/[()]/g, '').split(',').map(Number);
      const out = new Uint8Array(f.length);
      const view = new DataView(out.buffer);
      parts.slice(0, f.length / 4).forEach((n, i) => {
        if (Number.isNaN(n)) { throw new Error(`"${v}" is not a number.`); }
        view.setFloat32(i * 4, n, true);
      });
      return out;
    }
    default:
      return parseHex(v);
  }
}

const isTail = (type: string) => type === 'cstr' || type === 'hex';

/**
 * One message encoded: [class][id][body] for app messages, the record body for SCERT. Fields left empty are zero;
 * `values.Payload` (hex) goes after the fields, which is how a message without a layout gets a body.
 */
export function encodeMessage(entry: CatalogEntry, values: Record<string, string>): Uint8Array {
  const given = (name: string) => (values[name] ?? '').trim() !== '';
  let fixedEnd = 0;
  for (const f of entry.fields) {
    if (!isTail(f.type) && (!f.optional || given(f.name))) { fixedEnd = Math.max(fixedEnd, f.offset + f.length); }
  }
  let body: Uint8Array = new Uint8Array(Math.max(entry.size ?? 0, fixedEnd));
  let tail: Uint8Array = new Uint8Array(0);
  let tailAt = body.length;
  for (const f of entry.fields) {
    if (!given(f.name)) { continue; }
    let enc: Uint8Array;
    try { enc = encodeValue(f, values[f.name]); } catch (err) { throw new Error(`${f.name}: ${(err as Error).message}`); }
    if (isTail(f.type)) { tailAt = Math.min(tailAt, f.offset); tail = enc; continue; }
    body.set(enc.subarray(0, Math.min(enc.length, f.length)), f.offset);
  }
  body = Uint8Array.from([...body.subarray(0, Math.min(tailAt, body.length)), ...tail]);
  // Derived fields (a chat message's size = len(text) + 6), unless typed.
  for (const f of entry.fields) {
    const m = f.auto?.trim().match(/^len\((\w+)\)\s*\+\s*(\d+)$/);
    if (!m || given(f.name)) { continue; }
    const size = latin1(values[m[1]] ?? '').length + Number(m[2]);
    if (f.offset + f.length > body.length) { const b = new Uint8Array(f.offset + f.length); b.set(body); body = b; }
    body.set(le(BigInt(size), f.length), f.offset);
    // The game sends exactly `size` bytes.
    if (f.name === 'size' && body.length < size) { const b = new Uint8Array(size); b.set(body); body = b; }
  }
  if (given('Payload')) { body = Uint8Array.from([...body, ...parseHex(values.Payload)]); }
  return entry.protocol === 'SCERT' ? body : Uint8Array.from([entry.cls, entry.id, ...body]);
}

/**
 * A SCERT record around an app message (or a SCERT body): [type][length:u16 LE][target prefix][payload]. `target`
 * fills APP_SINGLE's u16 (the target, or from the server the source) and APP_LIST's one-entry list. With a key the
 * record is RC4-encrypted: [type | 0x80][length][hash:4][ciphertext].
 */
export function wrapScert(type: number, payload: Uint8Array, target = 0, key?: Uint8Array, context = 3): Uint8Array {
  const prefix = type === 0x03 || type === 0x33 ? [target & 0xff, (target >> 8) & 0xff]
    : type === 0x04 || type === 0x34 ? [1, target & 0xff, (target >> 8) & 0xff] : [];
  const plain = Uint8Array.from([...prefix, ...payload]);
  if (plain.length > 0xffff) { throw new Error('A SCERT record holds at most 65535 bytes.'); }
  const len = [plain.length & 0xff, plain.length >> 8];
  if (!key) { return Uint8Array.from([type, ...len, ...plain]); }
  const { cipher, hash } = encrypt(key, context, plain);
  return Uint8Array.from([type | 0x80, ...len, ...hash, ...cipher]);
}

// ── Frames ───────────────────────────────────────────────────────────────────

/** Where a frame's TCP or UDP payload is, or null for anything that is not IPv4 TCP/UDP. */
export function locatePayload(frame: Uint8Array): { protocol: 6 | 17; offset: number; length: number } | null {
  if (frame.length < 34 || frame[12] !== 0x08 || frame[13] !== 0x00) { return null; }
  const ihl = (frame[14] & 0x0f) * 4;
  const protocol = frame[23];
  const l4 = 14 + ihl;
  const ipEnd = Math.min(14 + ((frame[16] << 8) | frame[17]), frame.length);
  let offset: number;
  if (protocol === 6 && frame.length >= l4 + 20) { offset = l4 + (frame[l4 + 12] >> 4) * 4; }
  else if (protocol === 17 && frame.length >= l4 + 8) { offset = l4 + 8; }
  else { return null; }
  return offset <= frame.length ? { protocol, offset, length: Math.max(ipEnd - offset, 0) } : null;
}

/** A copy of the frame with its TCP/UDP payload replaced and its lengths and checksums made right. */
export function replacePayload(frame: Uint8Array, payload: Uint8Array): Uint8Array {
  const at = locatePayload(frame);
  if (!at) { throw new Error('This frame is not IPv4 TCP or UDP, so it has no payload to replace.'); }
  const out = new Uint8Array(at.offset + payload.length);
  out.set(frame.subarray(0, at.offset));
  out.set(payload, at.offset);
  setIpLength(out, out.length - 14);
  fixChecksums(out);
  return out;
}

/**
 * Lengths and checksums made right after a hand edit, in place. The IPv4 length follows the frame's, except for a
 * minimum-size (60-byte) frame whose shorter length is Ethernet padding.
 */
export function fixFrame(frame: Uint8Array): Uint8Array {
  if (frame.length < 34 || frame[12] !== 0x08 || frame[13] !== 0x00) { return frame; }
  const oldTotal = (frame[16] << 8) | frame[17];
  if (!(frame.length === 60 && oldTotal < 46)) { setIpLength(frame, frame.length - 14); }
  fixChecksums(frame);
  return frame;
}

function setIpLength(frame: Uint8Array, length: number): void {
  const v = Math.min(length, 0xffff);
  frame[16] = v >> 8;
  frame[17] = v & 0xff;
}

function sum16(data: Uint8Array, start: number, end: number): number {
  let sum = 0;
  let i = start;
  for (; i + 1 < end; i += 2) { sum += (data[i] << 8) | data[i + 1]; }
  if (i < end) { sum += data[i] << 8; }
  return sum;
}

function fold(sum: number): number {
  while (sum > 0xffff) { sum = (sum & 0xffff) + Math.floor(sum / 0x10000); }
  return ~sum & 0xffff;
}

function fixChecksums(frame: Uint8Array): void {
  const ihl = (frame[14] & 0x0f) * 4;
  if (frame.length < 14 + ihl) { return; }
  frame[24] = frame[25] = 0;
  const ipSum = fold(sum16(frame, 14, 14 + ihl));
  frame[24] = ipSum >> 8;
  frame[25] = ipSum & 0xff;
  const at = locatePayload(frame);
  if (!at) { return; }
  const l4 = 14 + ihl;
  const l4Len = Math.min(((frame[16] << 8) | frame[17]) - ihl, frame.length - l4);
  if (l4Len <= 0) { return; }
  // Pseudo-header: source, destination, protocol, length.
  const pseudo = sum16(frame, 26, 34) + at.protocol + l4Len;
  if (at.protocol === 17) {
    frame[l4 + 4] = l4Len >> 8;
    frame[l4 + 5] = l4Len & 0xff;
    frame[l4 + 6] = frame[l4 + 7] = 0;
    const c = fold(pseudo + sum16(frame, l4, l4 + l4Len)) || 0xffff;
    frame[l4 + 6] = c >> 8;
    frame[l4 + 7] = c & 0xff;
  } else if (l4Len >= 20) {
    frame[l4 + 16] = frame[l4 + 17] = 0;
    const c = fold(pseudo + sum16(frame, l4, l4 + l4Len));
    frame[l4 + 16] = c >> 8;
    frame[l4 + 17] = c & 0xff;
  }
}
