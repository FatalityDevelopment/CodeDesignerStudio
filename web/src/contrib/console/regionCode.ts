// Where a memory region is code: the CPU that runs it and the address it has there, so the Run view opens a region
// in Disassembly the way Code Designer did. A space is a CPU's code when it is the CPU's code space, or when the
// code space shows it (a region mirroring it: EE RAM at 0x00000000, the scratchpad at 0x70000000, the BIOS at
// 0xBFC00000 on the EE's bus). Spaces no CPU runs code from (VU memory, video RAM) are not code.

import type { Cpu, MemorySpace, Region } from './cdp';

export interface CodeView { cpu: string; address: number }

function flatten(regions: Region[]): Region[] {
  return regions.flatMap(r => [r, ...flatten(r.children ?? [])]);
}

/**
 * Where to disassemble `space`: its CPU and the address of its start in that CPU's code space, or the CPU's PC
 * when that is inside it. Undefined when no CPU runs code from it.
 */
export function codeViewOf(space: MemorySpace, cpus: Cpu[], spaces: MemorySpace[], pcs: Record<string, number> = {}): CodeView | undefined {
  for (const cpu of cpus) {
    const code = spaces.find(s => s.id === cpu.code_space);
    if (!code) { continue; }
    const pc = pcs[cpu.id];
    if (code.id === space.id) {
      const first = flatten(code.regions)[0];
      return { cpu: cpu.id, address: pc ?? first?.start ?? code.base ?? 0 };
    }
    // The first view of the space on the CPU's bus (the cached one comes first).
    const view = flatten(code.regions).find(r => r.mirror_of?.space === space.id);
    if (view) {
      const start = view.start;
      const inside = pc !== undefined && pc >= view.start && pc < view.start + view.length;
      return { cpu: cpu.id, address: inside ? pc : start };
    }
  }
  return undefined;
}

/**
 * The memory an address of a space is backed by: an address on a CPU's bus (EE 0x80100000) as the space and offset it
 * mirrors (ee-ram 0x100000). Undefined when the address is in no mirror (it is the space's own, or I/O).
 */
export function physicalOf(spaceId: string, address: number, spaces: MemorySpace[]): { space: string; address: number } | undefined {
  const bus = spaces.find(s => s.id === spaceId);
  if (!bus) { return undefined; }
  // The innermost region holding the address that shows another space.
  const hit = flatten(bus.regions).filter(r => r.mirror_of && address >= r.start && address < r.start + r.length).pop();
  if (!hit?.mirror_of) { return undefined; }
  return { space: hit.mirror_of.space, address: address - hit.start + (hit.mirror_of.address ?? 0) };
}
