// Code Designer's labels: typed entries in named sets per game, read and written in its label-set JSON so sets move
// between Code Designer and Studio as they are. A child entry (a struct member, a field behind a pointer) is anchored
// to its parent: its address is a path, "0x0044D648:+0x0014:+0x0000", resolved at run time by reading the pointer at
// each step and adding the offset (Code Designer's resolveMemberPath). That is what lets labels map live structures.

/** Code Designer's label types (LabelType.cs), as its JSON writes them. */
export const LABEL_TYPES = ['Address', 'Struct', 'Function', 'Array', 'ArrayOfPointers', 'LinkedList', 'String', 'Pointer', 'Float', 'Value'] as const;
export type LabelType = typeof LABEL_TYPES[number];

/** Code Designer's value types for a label's data. */
export const VALUE_TYPES = ['u8', 'u16', 'u32', 'u64', 's8', 's16', 's32', 's64', 'float', 'double', 'pointer', 'string'] as const;

/** One label, as Code Designer's LabelEntry.cs writes it (fields left out when they hold their default). */
export interface LabelEntry {
  /** Hex address ("0x001C8A00") for a root entry; for a child, its path ("0x0044D648:+0x0014"). */
  address: string;
  parentAddress?: string;
  offset?: number;
  name: string;
  comment?: string;
  valueType?: string;
  hidden?: boolean;
  /** Its live value is read and shown. */
  dynamic?: boolean;
  type?: LabelType;
  argRegs?: string[];
  returnRegs?: string[];
  elementStride?: number;
  elementCount?: number;
  nodeNextOffset?: number;
  nodeSize?: number;
}

/** A named collection of labels for one game, as Code Designer's LabelSet.cs writes it. */
export interface LabelSetData {
  setName: string;
  gameId?: string;
  isBuiltIn: boolean;
  isSystem: boolean;
  /** The memory space its addresses are in (a Describe space id); Studio's addition, left out for the EE's. */
  space?: string;
  entries: LabelEntry[];
}

/** The space labels are in unless a set says otherwise: the EE's. */
export const EE_SPACE = 'ee';
/** IOP RAM, where the IOP's code and its modules' labels are. */
export const IOP_SPACE = 'iop-ram';
/** Code Designer names its IOP module sets "IOP: cdvdman"; their addresses are IOP RAM's. */
const IOP_SET = /^IOP:\s/;

/** The space a set's addresses are in: its own, IOP RAM for Code Designer's IOP sets, else the EE's. */
export function setSpace(set: Pick<LabelSetData, 'setName' | 'space'>): string {
  return set.space || (IOP_SET.test(set.setName) ? IOP_SPACE : EE_SPACE);
}

/** The type an entry has (Address when the file leaves it out). */
export function typeOf(e: Pick<LabelEntry, 'type'>): LabelType {
  return e.type ?? 'Address';
}

/** "0x001C8A00", as Code Designer writes addresses. */
export function hexAddress(address: number): string {
  return `0x${(address >>> 0).toString(16).toUpperCase().padStart(8, '0')}`;
}

/** A child's address: its parent's path and its offset ("0x0044D648:+0x0014"). */
export function childAddress(parent: string, offset: number): string {
  return `${parent}:+0x${offset.toString(16).toUpperCase().padStart(4, '0')}`;
}

/** A path's root address and the offsets to follow from it; null when it is not one. */
export function parsePath(path: string): { root: number; offsets: number[] } | null {
  const [first, ...rest] = path.split(':');
  const root = Number.parseInt(first.replace(/^0x/i, ''), 16);
  if (!/^(0x)?[0-9a-f]{1,8}$/i.test(first.trim()) || Number.isNaN(root)) { return null; }
  const offsets: number[] = [];
  for (const part of rest) {
    const offset = Number.parseInt(part.replace(/^\+?(0x)?/i, ''), 16);
    if (Number.isNaN(offset)) { return null; }
    offsets.push(offset);
  }
  return { root: root >>> 0, offsets };
}

const FIELD_ORDER: Array<keyof LabelEntry> = [
  'address', 'parentAddress', 'offset', 'name', 'comment', 'valueType', 'hidden', 'dynamic', 'type',
  'argRegs', 'returnRegs', 'elementStride', 'elementCount', 'nodeNextOffset', 'nodeSize',
];

/** An entry with Code Designer's field order and its defaults left out (an Address type, false flags). */
function tidy(e: LabelEntry): LabelEntry {
  const out: Record<string, unknown> = {};
  for (const key of FIELD_ORDER) {
    const value = e[key];
    if (value === undefined || value === null || value === false || value === '') { continue; }
    if (key === 'type' && value === 'Address') { continue; }
    if (Array.isArray(value) && !value.length) { continue; }
    out[key] = value;
  }
  return out as unknown as LabelEntry;
}

/** A set as Code Designer writes it: two-space JSON, entries in address order. */
export function serializeLabelSet(set: LabelSetData): string {
  const entries = [...set.entries].sort((a, b) => a.address.localeCompare(b.address)).map(tidy);
  const data: LabelSetData = { setName: set.setName, gameId: set.gameId, isBuiltIn: set.isBuiltIn, isSystem: set.isSystem, space: set.space, entries };
  if (!set.gameId) { delete data.gameId; }
  if (!set.space || set.space === EE_SPACE) { delete data.space; }
  return `${JSON.stringify(data, null, 2)}\n`;
}

/** A set from a file's text (Code Designer's or Studio's); entries that are not labels are skipped. */
export function parseLabelSet(text: string, fallbackName: string): LabelSetData {
  const data = JSON.parse(text.replace(/^﻿/, '')) as Partial<LabelSetData> & { entries?: unknown };
  const types = new Set<string>(LABEL_TYPES);
  const entries: LabelEntry[] = [];
  for (const raw of Array.isArray(data.entries) ? data.entries as unknown as Array<Record<string, unknown>> : []) {
    if (typeof raw.address !== 'string' || typeof raw.name !== 'string' || !raw.name || !parsePath(raw.address)) { continue; }
    const type = typeof raw.type === 'string' && types.has(raw.type) ? raw.type as LabelType : undefined;
    entries.push(tidy({ ...(raw as unknown as LabelEntry), type }));
  }
  return {
    setName: typeof data.setName === 'string' && data.setName ? data.setName : fallbackName,
    gameId: typeof data.gameId === 'string' ? data.gameId : undefined,
    isBuiltIn: data.isBuiltIn === true,
    isSystem: data.isSystem === true,
    ...(typeof data.space === 'string' && data.space ? { space: data.space } : {}),
    entries,
  };
}

/** Reads `length` bytes at each address at once (CDP Memory.ReadMany); null for what cannot be read. */
export type ReadMany = (addresses: number[], length: number) => Promise<Array<Uint8Array | null>>;

const word = (b: Uint8Array) => (b[0] | (b[1] << 8) | (b[2] << 16) | (b[3] << 24)) >>> 0;

/**
 * Where each path is now: its root, then for each offset the pointer read there plus the offset. A path whose pointer
 * is null or unreadable has no address. Paths are walked a depth at a time, one read for all of them, so a set of
 * hundreds of members costs as many reads as its deepest path is long.
 */
export async function resolvePaths(paths: ReadonlyArray<string>, read: ReadMany): Promise<Map<string, number | null>> {
  const state = new Map<string, { at: number | null; offsets: number[]; step: number }>();
  for (const p of paths) {
    const parsed = parsePath(p);
    state.set(p, parsed ? { at: parsed.root, offsets: parsed.offsets, step: 0 } : { at: null, offsets: [], step: 0 });
  }
  for (;;) {
    const pending = [...state.values()].filter(s => s.at !== null && s.step < s.offsets.length);
    if (!pending.length) { break; }
    const addresses = [...new Set(pending.map(s => s.at!))];
    const read32 = await read(addresses, 4);
    const pointer = new Map(addresses.map((a, k) => [a, read32[k] && read32[k]!.length >= 4 ? word(read32[k]!) : 0]));
    for (const s of pending) {
      const base = pointer.get(s.at!) ?? 0;
      s.at = base === 0 ? null : (base + s.offsets[s.step]) >>> 0;
      s.step++;
    }
  }
  return new Map([...state].map(([p, s]) => [p, s.at]));
}

/** Bytes a live read of an entry takes (strings read on to their zero). */
export function liveLength(e: Pick<LabelEntry, 'type' | 'valueType'>): number {
  const vt = e.valueType?.toLowerCase();
  if (typeOf(e) === 'String' || vt === 'string') { return 64; }
  return vt === 'u64' || vt === 's64' || vt === 'double' ? 8 : 4;
}

const printable = (b: number) => b >= 0x20 && b < 0x7f;

/** A zero-terminated string from bytes (latin-1), or null when the first byte is not printable text. */
export function stringOf(bytes: Uint8Array): string | null {
  if (!bytes.length || !printable(bytes[0])) { return null; }
  const end = bytes.indexOf(0);
  return String.fromCharCode(...bytes.subarray(0, end < 0 ? bytes.length : end));
}

const floatText = (v: number, digits: number) => (Number.isFinite(v) ? v.toPrecision(digits) : Number.isNaN(v) ? 'NaN' : v > 0 ? 'Inf' : '-Inf');

/** A live value as Code Designer shows it (formatLiveValueByEntryType): pointers and addresses in hex, floats to 7
 *  digits, values in decimal, the rest by value type (hex when it has none). Strings show their text. */
export function formatLive(bytes: Uint8Array, e: Pick<LabelEntry, 'type' | 'valueType'>): string {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const type = typeOf(e);
  const vt = e.valueType?.toLowerCase();
  if (type === 'String' || vt === 'string') { return stringOf(bytes) ?? ''; }
  if (bytes.length < 4) { return ''; }
  if (type === 'Pointer' || type === 'Address' && !vt) { return hexAddress(view.getUint32(0, true)); }
  if (type === 'Float') { return floatText(view.getFloat32(0, true), 7); }
  if (type === 'Value' && !vt) { return String(view.getUint32(0, true)); }
  switch (vt) {
    case 'u8': return String(view.getUint8(0));
    case 'u16': return String(view.getUint16(0, true));
    case 'u32': return String(view.getUint32(0, true));
    case 's8': return String(view.getInt8(0));
    case 's16': return String(view.getInt16(0, true));
    case 's32': return String(view.getInt32(0, true));
    case 'u64': return bytes.length >= 8 ? String(view.getBigUint64(0, true)) : '';
    case 's64': return bytes.length >= 8 ? String(view.getBigInt64(0, true)) : '';
    case 'float': return floatText(view.getFloat32(0, true), 7);
    case 'double': return bytes.length >= 8 ? floatText(view.getFloat64(0, true), 15) : '';
    default: return hexAddress(view.getUint32(0, true));
  }
}

/** The name a label shows in the listing: functions as Code Designer marks them (FNC_Name), members by their path
 *  of names ("PlayerState.health"). `parents` names an entry's parent by address. */
export function displayName(e: LabelEntry, parents: ReadonlyMap<string, LabelEntry>): string {
  const own = typeOf(e) === 'Function' && !/^FNC_/i.test(e.name) ? `FNC_${e.name}` : e.name;
  const chain: string[] = [];
  for (let p = e.parentAddress ? parents.get(e.parentAddress) : undefined, depth = 0; p && depth < 16; p = p.parentAddress ? parents.get(p.parentAddress) : undefined, depth++) {
    chain.unshift(p.name);
  }
  return chain.length ? `${chain.join('.')}.${own}` : own;
}
