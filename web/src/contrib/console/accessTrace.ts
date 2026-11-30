// Access traces: which instructions load and store in chosen ranges ("every instruction touching the CDVD S-command
// registers"), recorded by the emulator's Trace service (trace.access). The ranges to trace, the trace running, and
// what it recorded live here; the Access Trace editor shows them. Each record is decoded against Describe (the
// register it touched) and the labels (the function the instruction is in).

import { signal } from '../../base/signals';
import { cdp, cdpCollect, hasCapability, moduleName, modules } from './consoleService';
import { fromBase64, hex, type TargetDescription, type TraceRecord } from './cdp';
import { registerAt } from './hardwareMap';
import { labelAddress, labelNear, labelText, moduleLabelNear } from './labels';

export interface TraceRange { space: string; address: number; length: number; name: string }

export interface TraceRun {
  /** The emulator's id for the running or last trace. */
  id?: string;
  running: boolean;
  records: TraceRecord[];
  /** Records the trace made, when more than were read. */
  total?: number;
  error?: string;
  /** The loaded modules when it started, to tell whether they changed while it ran. */
  modulesAtStart?: string;
  /**
   * Modules loaded or unloaded while it ran: records the emulator gave no module for (a module still starting, the
   * IOP rebooting, an emulator that does not say) are named from the code loaded now, which may not be what ran.
   */
  modulesChanged?: boolean;
}

const moduleIds = () => modules().map(m => m.id).join(',');

/** Spaces whose accesses the server traces: the CPUs' buses. */
export const TRACEABLE_SPACES = ['ee', 'ee-ram', 'iop'];
/** Records read back, at most. */
export const READ_LIMIT = 100_000;

export const traceRanges = signal<TraceRange[]>([]);
export const traceRun = signal<TraceRun>({ running: false, records: [] });

export function canTrace(space: string): boolean {
  return hasCapability('trace.access') && TRACEABLE_SPACES.includes(space);
}

export function addTraceRange(range: TraceRange): void {
  traceRanges.update(list => list.some(r => r.space === range.space && r.address === range.address && r.length === range.length)
    ? list : [...list, range]);
}

export function removeTraceRange(range: TraceRange): void {
  traceRanges.update(list => list.filter(r => r !== range));
}

/** "iop 1f402016 3" or "ee 0x1000a000 0x100": a space, a hex address, and a length (hex with 0x, else decimal). */
export function parseTraceRange(text: string): TraceRange | string {
  const [space, at, size] = text.trim().split(/\s+/);
  if (!space || !at) { return 'Type a space, an address and a length: iop 1f402016 3'; }
  if (!TRACEABLE_SPACES.includes(space)) { return `Accesses are traced in ${TRACEABLE_SPACES.join(', ')}.`; }
  const address = parseInt(at.replace(/^0x/i, ''), 16);
  const length = size === undefined ? 4 : /^0x/i.test(size) ? parseInt(size.slice(2), 16) : parseInt(size, 10);
  if (!Number.isFinite(address) || !/^(0x)?[0-9a-f]+$/i.test(at)) { return `"${at}" is not a hex address.`; }
  if (!Number.isFinite(length) || length <= 0) { return `"${size}" is not a length.`; }
  return { space, address, length, name: `${space} ${hex(address)}+${length}` };
}

export async function startTrace(): Promise<void> {
  const ranges = traceRanges();
  if (!ranges.length) { return; }
  try {
    const reply = await cdp<{ id: string }>('Trace', 'Start', {
      kind: 'TRACE_KIND_ACCESS', ranges: ranges.map(r => ({ space: r.space, address: r.address, length: r.length })),
    });
    traceRun.set({ id: reply.id, running: true, records: [], modulesAtStart: moduleIds() });
  } catch (err) {
    traceRun.set({ running: false, records: [], error: (err as Error).message });
  }
}

export async function stopTrace(): Promise<void> {
  const id = traceRun().id;
  if (!id) { return; }
  try {
    const stopped = await cdp<{ records: number }>('Trace', 'Stop', { id });
    const records = await cdpCollect<TraceRecord>('Trace', 'Records', { id, limit: READ_LIMIT }, READ_LIMIT);
    const modulesChanged = traceRun().modulesAtStart !== moduleIds();
    traceRun.set({ id, running: false, records, total: stopped.records, modulesChanged });
  } catch (err) {
    traceRun.set({ id, running: false, records: [], error: (err as Error).message });
  }
}

export interface DecodedAccess {
  cpu: string;
  pc: number;
  /** The function the instruction is in ("sceCdApplySCmd+0x40"), from the labels. */
  where?: string;
  write: boolean;
  space: string;
  address: number;
  /** The register it touched ("CDVD_S_COMMAND"), or "+offset" into one. */
  register?: string;
  length: number;
  value: string;
}

/** A record named from the code loaded now, after modules changed: it may name code that was not there then. */
export function namedFromNow(run: TraceRun, r: TraceRecord): boolean {
  return !!run.modulesChanged && r.cpu === 'iop' && !r.module;
}

/** A record decoded for display. */
export function decodeAccess(d: TargetDescription | null, r: TraceRecord): DecodedAccess | undefined {
  const a = r.access;
  if (!a?.address) { return undefined; }
  const cpu = d?.cpus.find(c => c.id === r.cpu);
  const pc = cpu && d ? labelAddress(d, cpu.code_space, r.pc) : r.pc;
  let where: string | undefined;
  if (r.module) {
    // Named from the module that ran, as it was then: an IOP reboot may have put other code at this address since.
    const near = moduleLabelNear(r.module, pc);
    where = near ? labelText(near) : `${moduleName(r.module) ?? r.module}+0x${(r.module_offset ?? 0).toString(16)}`;
  } else {
    const near = cpu ? labelNear(cpu.code_space, pc) : undefined;
    where = near && labelText(near);
  }
  const space = d?.spaces.find(s => s.id === a.address!.space);
  const hit = space ? registerAt(space.regions, a.address.address) : undefined;
  const offset = hit ? a.address.address - hit.register.address : 0;
  const bytes = a.value ? fromBase64(a.value.bytes) : new Uint8Array();
  let value = '';
  for (let i = bytes.length - 1; i >= 0; i--) { value += bytes[i].toString(16).padStart(2, '0'); }
  return {
    cpu: r.cpu, pc: r.pc, where, write: a.write, space: a.address.space,
    address: a.address.address, register: hit && (offset ? `${hit.register.name}+${offset}` : hit.register.name),
    length: a.length, value,
  };
}

/** The ranges as text, for the editor's title line. */
export function rangesText(ranges: TraceRange[]): string {
  return ranges.map(r => r.name).join(', ');
}
