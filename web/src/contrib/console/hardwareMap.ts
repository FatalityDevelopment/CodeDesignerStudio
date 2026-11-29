// Device registers from what the target describes: which register holds an address, what its fields hold, and
// how much of a region is mapped. Everything here works on Describe's regions, whichever emulator sent them.

import type { Bitfield, IoRegister, Region } from './cdp';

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
