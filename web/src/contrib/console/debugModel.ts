// The debugger's shared state over the Console Debug Protocol: breakpoints, register values (and which changed
// since the last pause), and small helpers the views share. Console-neutral: CPUs, spaces and registers come
// from Describe.

import { signal } from '../../base/signals';
import { error as showError } from '../../platform/notifications';
import { CdpError, cdp, description, status } from './consoleService';
import type { Breakpoint, Cpu, MemorySpace, Region, Value } from './cdp';

export const breakpoints = signal<Breakpoint[]>([]);

export async function refreshBreakpoints(): Promise<void> {
  if (status().state !== 'connected') { breakpoints.set([]); return; }
  try { breakpoints.set((await cdp<{ breakpoints: Breakpoint[] }>('Breakpoints', 'List')).breakpoints); }
  catch { breakpoints.set([]); }
}

function report(what: string, err: unknown): void {
  // The emulator's own reason when it gives one ("IOP watchpoints work on the iop-ram and iop spaces").
  const message = err instanceof CdpError && err.unimplemented && !(err as Error).message ? 'the emulator does not support this' : (err as Error).message;
  showError(`${what}: ${message}`);
}

/** Sets an execution breakpoint at an address of a CPU's code space, or removes the one there. */
export async function toggleBreakpoint(cpu: Cpu, address: number): Promise<void> {
  const existing = breakpoints().find(b => b.kind === 'BREAKPOINT_KIND_EXECUTE' && b.cpu === cpu.id && b.address.address === address);
  try {
    if (existing) { await cdp('Breakpoints', 'Remove', { id: existing.id }); }
    else {
      await cdp('Breakpoints', 'Set', {
        breakpoint: { kind: 'BREAKPOINT_KIND_EXECUTE', cpu: cpu.id, address: { space: cpu.code_space, address }, action: 'BREAKPOINT_ACTION_PAUSE', enabled: true },
      });
    }
  } catch (err) { report('Breakpoint', err); }
  await refreshBreakpoints();
}

export async function addWatchpoint(cpu: Cpu, space: string, address: number, length: number, kind: 'READ' | 'WRITE' | 'ACCESS'): Promise<void> {
  try {
    await cdp('Breakpoints', 'Set', {
      breakpoint: { kind: `BREAKPOINT_KIND_${kind}`, cpu: cpu.id, address: { space, address }, length, action: 'BREAKPOINT_ACTION_PAUSE', enabled: true },
    });
  } catch (err) { report('Watchpoint', err); }
  await refreshBreakpoints();
}

export async function setBreakpointEnabled(id: number, enabled: boolean): Promise<void> {
  try { await cdp('Breakpoints', 'SetEnabled', { id, enabled }); } catch (err) { report('Breakpoint', err); }
  await refreshBreakpoints();
}

export async function removeBreakpoint(id: number): Promise<void> {
  try { await cdp('Breakpoints', 'Remove', { id }); } catch (err) { report('Breakpoint', err); }
  await refreshBreakpoints();
}

/** Register values by CPU, and the previous pause's, to show what changed. */
export const registerValues = signal<Record<string, { values: Record<string, Value>; previous: Record<string, Value> }>>({});

export async function refreshRegisters(cpu: string): Promise<void> {
  try {
    const reply = await cdp<{ values: Record<string, Value> }>('Registers', 'Read', { cpu });
    registerValues.update(all => ({ ...all, [cpu]: { values: reply.values, previous: all[cpu]?.values ?? reply.values } }));
  } catch { /* the view shows nothing for this CPU */ }
}

/** Register ids whose value differs between two readings. */
export function changedRegisters(values: Record<string, Value>, previous: Record<string, Value>): Set<string> {
  return new Set(Object.keys(values).filter(id => previous[id] && previous[id].bytes !== values[id].bytes));
}

/**
 * An address typed by a person: hex with or without 0x, or decimal with a leading `#`. Null when not a number.
 */
export function parseAddress(text: string): number | null {
  const t = text.trim().replace(/_/g, '');
  if (/^#\d+$/.test(t)) { return Number(t.slice(1)); }
  const hexText = t.replace(/^0x/i, '');
  return /^[0-9a-f]+$/i.test(hexText) && hexText.length <= 16 ? parseInt(hexText, 16) : null;
}

/** The innermost region holding an address, if any. */
export function regionAt(regions: Region[], address: number): Region | undefined {
  for (const r of regions) {
    if (address >= r.start && address < r.start + r.length) { return regionAt(r.children, address) ?? r; }
  }
  return undefined;
}

/**
 * Why a CPU should not be sent to an address (Go To, Set PC, a branch target), or null when it may. An address past
 * the CPU's address bits, outside its code space, or where the space maps nothing is refused here: some emulators
 * hang reading such an address (the DS's unmapped buses), and nothing useful is there.
 */
export function codeAddressProblem(cpu: Pick<Cpu, 'name' | 'address_bits'>, space: Pick<MemorySpace, 'name' | 'base' | 'size' | 'regions'> | undefined, address: number): string | null {
  const hex = (n: number) => `0x${n.toString(16).toUpperCase()}`;
  if (!Number.isSafeInteger(address) || address < 0) { return 'That is not an address.'; }
  const bits = Math.min(cpu.address_bits || 64, 53);
  if (bits < 53 && address >= 2 ** bits) { return `${hex(address)} is past the ${cpu.name}'s ${cpu.address_bits}-bit addresses.`; }
  if (!space) { return null; }
  if (space.size > 0 && (address < space.base || address >= space.base + space.size)) {
    return `${hex(address)} is outside ${space.name} (${hex(space.base)} to ${hex(space.base + space.size - 1)}).`;
  }
  if (space.regions.length && !regionAt(space.regions, address)) {
    return `Nothing is mapped at ${hex(address)} in ${space.name}.`;
  }
  return null;
}

/** Hex digits for an address in a space of this size. */
export function addressDigits(size: number): number {
  return Math.max(4, Math.ceil(Math.log2(Math.max(size, 2)) / 4));
}

/** The CPU views default to: the one that paused, else the first. */
export function defaultCpu(): Cpu | undefined {
  return description()?.cpus[0];
}

/** Printable ASCII for a byte (`.` otherwise), for the memory view's text column. */
export function asciiOf(byte: number): string {
  return byte >= 0x20 && byte < 0x7f ? String.fromCharCode(byte) : '.';
}

/** Applies a written hex digit to a byte: the high nibble first, then the low. */
export function typeNibble(byte: number, digit: number, high: boolean): number {
  return high ? (digit << 4) | (byte & 0x0f) : (byte & 0xf0) | digit;
}
