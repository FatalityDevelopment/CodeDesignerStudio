// Device registers from what the target describes: which register holds an address, what its fields hold, and
// how much of a region is mapped. Everything here works on Describe's regions, whichever emulator sent them.

import { signal } from '../../base/signals';
import { toDisposable, type Disposable } from '../../base/disposable';
import type { Bitfield, IoRegister, Region, TargetDescription } from './cdp';

export interface RegisterHit { register: IoRegister; region: Region }

/** Bytes a register covers. */
export const registerBytes = (r: IoRegister) => Math.max(1, Math.ceil(r.bits / 8));

/** The device register covering an address, with the innermost region that lists it. */
export function registerAt(regions: Region[], address: number): RegisterHit | undefined {
  for (const region of regions) {
    if (address < region.start || address >= region.start + region.length) { continue; }
    const inner = registerAt(region.children, address);
    if (inner) { return inner; }
    const register = region.io_registers.find(r => address >= r.address && address < r.address + registerBytes(r));
    if (register) { return { register, region }; }
  }
  return undefined;
}

/** A register's value from its little-endian bytes. */
export function valueOf(bytes: Uint8Array): bigint {
  let v = 0n;
  for (let i = bytes.length - 1; i >= 0; i--) { v = (v << 8n) | BigInt(bytes[i]); }
  return v;
}

export interface DecodedField { field: Bitfield; value: bigint; name?: string }

/** A register value split into its fields, lowest first, with the name of each field's value where it has one. */
export function decodeFields(register: IoRegister, value: bigint): DecodedField[] {
  return [...register.fields].sort((a, b) => a.lsb - b.lsb).map(field => {
    const v = (value >> BigInt(field.lsb)) & ((1n << BigInt(field.width)) - 1n);
    return { field, value: v, name: field.values[v.toString()] };
  });
}

/** A field value as the panel shows it: decimal for one bit, else hex, with its name. */
export function fieldText(d: DecodedField): string {
  const n = d.field.width === 1 ? d.value.toString() : `0x${d.value.toString(16)}`;
  return d.name ? `${n} (${d.name})` : n;
}

export interface Coverage { registers: number; withFields: number }

/** How many registers a region (and the regions inside it) describes, and how many have their fields. */
export function coverage(region: Region): Coverage {
  return region.children.map(coverage).reduce(
    (sum, c) => ({ registers: sum.registers + c.registers, withFields: sum.withFields + c.withFields }),
    { registers: region.io_registers.length, withFields: region.io_registers.filter(r => r.fields.length).length },
  );
}

/** "214 registers, 168 with fields", or empty when the region lists none. */
export function coverageText(c: Coverage): string {
  if (!c.registers) { return ''; }
  return `${c.registers} register${c.registers === 1 ? '' : 's'}, ${c.withFields} with fields`;
}

// ------------------------------------------------------------------ maps from packs

/**
 * A pack's register map (`ps2 hardware-map` writes the PS2's): each space's hardware blocks as Describe regions.
 * It fills in what an emulator's Describe leaves out, for emulators that list no registers.
 */
export interface HardwareMap { format: number; system: string; source?: string; spaces: Record<string, Region[]> }

interface MapSource { system: string; url: string; from: string }
const sources = signal<MapSource[]>([]);
/** Maps fetched so far, by url. */
const loaded = signal<Record<string, HardwareMap>>({});
const fetching = new Set<string>();

/** Declares a pack's map file; it is fetched the first time a target for that console connects. */
export function registerHardwareMap(source: MapSource): Disposable {
  sources.update(list => [...list, source]);
  return toDisposable(() => sources.update(list => list.filter(s => s !== source)));
}

/** Fetches the maps declared for a console that have not been fetched yet. */
export async function fetchHardwareMaps(system: string): Promise<void> {
  await Promise.all(sources().filter(s => s.system === system && !fetching.has(s.url)).map(async s => {
    fetching.add(s.url);
    try {
      const res = await fetch(s.url);
      if (!res.ok) { throw new Error(`${res.status}`); }
      const map = await res.json() as HardwareMap;
      if (map.format !== 1 || typeof map.spaces !== 'object') { throw new Error(`format ${map.format} is not one this workbench reads`); }
      loaded.update(m => ({ ...m, [s.url]: { ...map, source: s.from } }));
    } catch (err) {
      fetching.delete(s.url);
      console.warn(`${s.from}: the register map did not load (${(err as Error).message})`);
    }
  }));
}

/** The fetched maps still declared for a console. */
export function hardwareMapsFor(system: string): HardwareMap[] {
  const have = loaded();
  return sources().filter(s => s.system === system && have[s.url]).map(s => have[s.url]);
}

const overlaps = (a: Region, b: Region) => a.start < b.start + b.length && b.start < a.start + a.length;
const covers = (outer: Region, inner: Region) => outer.start <= inner.start && inner.start + inner.length <= outer.start + outer.length;

/** Whether a region (or one inside it) already lists a register in the block's range. */
function describes(region: Region, block: Region): boolean {
  return region.io_registers.some(r => r.address >= block.start && r.address < block.start + block.length)
    || region.children.some(c => overlaps(c, block) && describes(c, block));
}

/** Regions with a block added where the emulator described nothing for it: inside the innermost region holding it. */
function addBlock(regions: Region[], block: Region): Region[] {
  if (regions.some(r => overlaps(r, block) && describes(r, block))) { return regions; }
  const same = regions.find(r => r.start === block.start && r.length === block.length && !r.children.length);
  if (same) {
    return regions.map(r => r === same ? { ...r, description: r.description || block.description, io_registers: block.io_registers } : r);
  }
  const parent = regions.find(r => covers(r, block));
  if (parent) { return regions.map(r => r === parent ? { ...r, children: addBlock(r.children, block) } : r); }
  return [...regions, block].sort((a, b) => a.start - b.start);
}

/** A description with the maps' registers added where the emulator listed none. */
export function withHardwareMaps(d: TargetDescription, maps: HardwareMap[]): TargetDescription {
  const mine = maps.filter(m => m.system === d.system.id);
  if (!mine.length) { return d; }
  const spaces = d.spaces.map(space => {
    const blocks = mine.flatMap(m => (m.spaces[space.id] ?? []).map(b => ({
      ...b, description: m.source ? `${b.description} (from the ${m.source})` : b.description,
    })));
    return blocks.length ? { ...space, regions: blocks.reduce(addBlock, space.regions) } : space;
  });
  return { ...d, spaces };
}
