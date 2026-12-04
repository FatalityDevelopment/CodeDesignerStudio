// Memory dumps read the way live memory is: opening one adds a CPU and a memory space of its own (virtualTarget in
// consoleService), and the CDP calls for them are answered here: Memory.Read and Memory.Write from and into the file,
// Code.Disassemble by the emulator's disassembler (through the running emulator when there is one, else its `disasm`
// command), Code.Assemble by the running emulator. So Disassembly, Memory, the hex strip, Go To, search,
// references, labels and the Address Editor work on a dump as on the EE, with or without an emulator.
//
// Dumps are of MIPS code (the PS2's EE and IOP): fixed 4-byte instructions, little-endian.

import { effect, signal, untracked } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { basename, fs } from '../../platform/fileSystem';
import { cdpRemote, resolveConfig, launchConfigurations, status, virtualTarget, CdpError, type LocalCdp } from './consoleService';
import { fromBase64, toBase64, type Cpu, type Instruction, type MemorySpace } from './cdp';
import { showDisassembly } from './disassemblyEditor';
import { activeWorkspace, workspaceLaunch } from './consoleWorkspace';
import { getSetting, settingsLoaded } from '../../platform/configuration';

export interface MemoryDump {
  /** The CPU's and the space's id: "dump-" and a hash of the path. */
  id: string;
  path: string;
  /** The address of the file's first byte. */
  base: number;
  size: number;
  /** The live CPU whose labels and disassembler it uses ("ee"). */
  like: string;
}

/** The dumps open (kept as {list}: storage merges objects, which an array would not survive). */
export const dumps = signal<MemoryDump[]>(((l: unknown) => (Array.isArray(l) ? l : []))(loadJson<{ list: MemoryDump[] }>('console.dumps', { list: [] }).list));

const INSTRUCTION = 4;

/** A short stable id for a path. */
export function dumpId(path: string): string {
  let h = 0x811c9dc5;
  for (const c of path.toLowerCase()) { h = Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0; }
  return `dump-${h.toString(16).padStart(8, '0')}`;
}

export function dumpOf(id: string | undefined): MemoryDump | undefined {
  return id ? dumps().find(d => d.id === id) : undefined;
}

function cpuOf(d: MemoryDump): Cpu {
  return {
    id: d.id, name: `${basename(d.path)} (dump)`, isa: 'mips-r5900', alternate_isas: [], big_endian: false, address_bits: 32,
    code_space: d.id, register_groups: [], independently_steppable: false, capabilities: ['code.disassemble', 'code.assemble'],
  };
}

function spaceOf(d: MemoryDump): MemorySpace {
  return {
    id: d.id, name: `${basename(d.path)} (dump)`, kind: 'SPACE_KIND_MEMORY', size: d.size, base: d.base, writable: true, big_endian: false,
    cpus: [d.id], watchable: false,
    regions: [{ id: d.id, name: basename(d.path), start: d.base, length: d.size, kind: 'REGION_KIND_RAM', description: d.path, mirror_of: null, view: '', children: [], io_registers: [] }],
  };
}

function publish(list: MemoryDump[]): void {
  dumps.set(list);
  saveJson('console.dumps', { list });
  virtualTarget.set({
    cpus: list.map(cpuOf), spaces: list.map(spaceOf), local: list.length ? answer : null,
    labelSpaces: Object.fromEntries(list.map(d => [d.id, d.like])),
  });
}

/** Reads `length` bytes at `address`; bytes outside the file are reported unreadable. */
async function read(d: MemoryDump, address: number, length: number): Promise<{ data: Uint8Array; unreadable: Array<{ offset: number; length: number }> }> {
  const data = new Uint8Array(length);
  const unreadable: Array<{ offset: number; length: number }> = [];
  const from = Math.max(address, d.base);
  const to = Math.min(address + length, d.base + d.size);
  if (from > address) { unreadable.push({ offset: 0, length: Math.min(length, from - address) }); }
  if (to > from) {
    const bytes = await fs.readRange(d.path, from - d.base, to - from);
    data.set(bytes.bytes, from - address);
    if (bytes.bytes.length < to - from) { unreadable.push({ offset: from - address + bytes.bytes.length, length: to - from - bytes.bytes.length }); }
  }
  if (to < address + length) { const at = Math.max(0, to - address); unreadable.push({ offset: at, length: length - at }); }
  return { data, unreadable };
}

const FLOW_CALL = new Set(['jal', 'jalr', 'bltzal', 'bgezal', 'bltzall', 'bgezall']);

/** An instruction from the disassembler's text, classified as the emulator's debug server does. */
export function instructionOf(address: number, word: number, text: string, afterBranch: boolean): Instruction {
  const m = /^(\S+)\s*(.*)$/.exec(text.trim());
  const mnemonic = m?.[1] ?? text;
  const operands = (m?.[2] ?? '').trim();
  const flow = FLOW_CALL.has(mnemonic) ? 'CALL'
    : (mnemonic === 'jr' && operands === 'ra') || mnemonic === 'eret' ? 'RETURN'
      : mnemonic === 'j' || mnemonic === 'jr' ? 'JUMP'
        : mnemonic === 'syscall' ? 'SYSCALL'
          : mnemonic === '.word' ? 'INVALID'
            : mnemonic.startsWith('b') && mnemonic !== 'break' ? 'BRANCH' : 'NORMAL';
  const last = operands.split(', ').pop() ?? '';
  const target = ['BRANCH', 'CALL', 'JUMP'].includes(flow) && /^0x[0-9a-f]+$/i.test(last) ? parseInt(last, 16) : null;
  const bytes = new Uint8Array([word & 0xff, (word >>> 8) & 0xff, (word >>> 16) & 0xff, (word >>> 24) & 0xff]);
  return {
    address, bytes: toBase64(bytes), mnemonic, operands, text, target, flow: `INSTRUCTION_FLOW_${flow}`, in_delay_slot: afterBranch,
  };
}

const delaySlot = (i: Instruction) => ['INSTRUCTION_FLOW_BRANCH', 'INSTRUCTION_FLOW_CALL', 'INSTRUCTION_FLOW_JUMP', 'INSTRUCTION_FLOW_RETURN'].includes(i.flow) && i.mnemonic !== 'eret';

/** Resolves once settings.json is read (the emulator's path is a setting). */
function settingsReady(): Promise<void> {
  if (untracked(settingsLoaded)) { return Promise.resolve(); }
  return new Promise(resolve => {
    const ref = effect(() => { if (settingsLoaded()) { queueMicrotask(() => { ref.destroy(); resolve(); }); } });
  });
}

/** The emulator program, for disassembling without one running. */
async function emulatorProgram(): Promise<string | undefined> {
  await settingsReady();
  const active = activeWorkspace();
  const config = active ? workspaceLaunch(active.path, active.workspace) : launchConfigurations('ps2')[0];
  if (config) {
    const resolved = await resolveConfig({ ...config, args: [], cwd: undefined }).catch(() => undefined);
    if (resolved?.program) { return resolved.program; }
  }
  return getSetting<string>('ps2Emulator.path') || undefined;
}

/** Disassembles `length` bytes of `d` from `address` (which must be inside the file), or `data` as if there. */
async function disassemble(d: MemoryDump, address: number, length: number, data?: Uint8Array): Promise<Instruction[]> {
  // With the emulator running: its debug server, given the bytes.
  if (status().state === 'connected' && d.like) {
    const bytes = data ?? (await read(d, address, length)).data;
    const reply = await cdpRemote<{ instructions: Instruction[] }>('Code', 'Disassemble', {
      cpu: d.like, address: { space: d.like, address }, data: toBase64(bytes),
    });
    return reply.instructions;
  }
  if (data) { throw new CdpError('Disassembling these bytes needs the emulator running.', 12); }
  const program = await emulatorProgram();
  if (!program) { throw new Error('No emulator to disassemble with: set Ps2Emulator\'s path in Settings or add a launch configuration.'); }
  const res = await fetch('/api/console/disasm', {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ program, path: d.path, offset: address - d.base, length, at: address }),
  });
  const body = await res.json();
  if (!res.ok) { throw new Error(body.error ?? `Disassembling failed (${res.status})`); }
  const out: Instruction[] = [];
  let after = false;
  for (const line of body as Array<{ address: number; word: number; text: string }>) {
    const i = instructionOf(line.address, line.word, line.text, after);
    after = delaySlot(i);
    out.push(i);
  }
  return out;
}

/** The dump a call is for: a CPU id, or a space in an address or range. */
function target(request: any): MemoryDump | undefined {
  return dumpOf(request?.cpu) ?? dumpOf(request?.range?.space) ?? dumpOf(request?.address?.space);
}

const unsupported = (what: string) => Promise.reject(new CdpError(`${what} does not apply to a memory dump.`, 12));

/** Answers the CDP calls for dumps (consoleService.cdp asks here first). */
const answer: LocalCdp = (service, method, request) => {
  const d = target(request);
  if (!d) { return undefined; }
  const call = `${service}.${method}`;
  switch (call) {
    case 'Memory.Read': {
      const { address, length } = request.range;
      return read(d, Number(address), Number(length)).then(r => ({ data: toBase64(r.data), unreadable: r.unreadable }));
    }
    case 'Memory.Write': {
      const address = Number(request.address.address);
      const bytes = fromBase64(request.data);
      if (address < d.base || address + bytes.length > d.base + d.size) { return Promise.reject(new CdpError('That is outside the dump.', 3)); }
      return fs.writeRange(d.path, address - d.base, bytes).then(() => ({}));
    }
    case 'Code.Disassemble': {
      const at = Number(request.address?.address ?? d.base);
      const data = request.data ? fromBase64(request.data) : undefined;
      if (data) { return disassemble(d, at, data.length, data).then(instructions => ({ instructions })); }
      const before = Math.max(0, Number(request.before ?? 0));
      const count = Math.max(1, Number(request.count ?? 32));
      const start = Math.max(d.base, at - (at % INSTRUCTION) - before * INSTRUCTION);
      const end = Math.min(d.base + d.size, at - (at % INSTRUCTION) + count * INSTRUCTION);
      if (end <= start) { return Promise.resolve({ instructions: [] }); }
      return disassemble(d, start, end - start).then(instructions => ({ instructions }));
    }
    case 'Code.Assemble': {
      if (status().state !== 'connected' || !d.like) { return unsupported('Assembling without the emulator running'); }
      return cdpRemote('Code', 'Assemble', { ...request, cpu: d.like });
    }
    case 'Registers.Read': return Promise.resolve({ values: {}, isa: 'mips-r5900' });
    case 'Memory.ReadMany': {
      return Promise.all((request.ranges ?? []).map((r: any) => read(d, Number(r.address), Number(r.length))))
        .then(rs => ({ results: rs.map(r => ({ data: toBase64(r.data), unreadable: r.unreadable })) }));
    }
    default: return unsupported(call);
  }
};

/** Opens a dump (adding it if new) in Disassembly; `base` is its first byte's address (default 0). */
export async function openMemoryDump(path: string, base?: number, like = 'ee'): Promise<MemoryDump> {
  const { size } = await fs.stat(path);
  const id = dumpId(path);
  const existing = dumpOf(id);
  const d: MemoryDump = { id, path, base: base ?? existing?.base ?? 0, size, like };
  publish([...dumps().filter(x => x.id !== id), d]);
  // EE programs start at 0x00100000; elsewhere, the start of the dump.
  const start = d.base <= 0x100000 && d.base + d.size > 0x100000 ? 0x100000 : d.base;
  showDisassembly(d.id, start);
  return d;
}

export function closeMemoryDump(id: string): void {
  publish(dumps().filter(d => d.id !== id));
}

/** Restores the dumps open last time (the files that still exist). */
export async function restoreMemoryDumps(): Promise<void> {
  const kept: MemoryDump[] = [];
  for (const d of dumps()) {
    try { kept.push({ ...d, size: (await fs.stat(d.path)).size }); } catch { /* gone */ }
  }
  publish(kept);
}
