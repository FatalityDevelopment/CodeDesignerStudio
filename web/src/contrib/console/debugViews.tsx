// The Run side bar's debugger views: Registers, Breakpoints, the Memory Map and Modules, all from what the target
// describes.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { showContextMenu } from '../../platform/contextMenu';
import { error as showError } from '../../platform/notifications';
import { cdp, description, hasCapability, modules, paused, pauseCount, status } from './consoleService';
import {
  breakpoints, changedRegisters, parseAddress, refreshBreakpoints, refreshRegisters, registerValues, removeBreakpoint,
  setBreakpointEnabled, toggleBreakpoint,
} from './debugModel';
import { showDisassembly } from './disassemblyEditor';
import { showMemory } from './memoryEditor';
import { fromBase64, hex, toBase64, valueHex, type Cpu, type Instruction, type IoRegister, type Module, type Region, type StackFrame, type Thread } from './cdp';
import { runSearch } from './disasmSearchRun';
import { groupedHex, operandTokens } from './disasmText';
import { coverage, coverageText } from './hardwareMap';
import { labelAddress, labelAt, labelCount, labelNear, labelText } from './labels';
import { canTrace } from './accessTrace';
import { showAccessTrace } from './accessTraceEditor';

/** A hex value typed for a register, as its little-endian bytes (base64). Null when not hex or too wide. */
export function registerBytes(text: string, bits: number): string | null {
  const digits = text.trim().replace(/^0x/i, '').replace(/_/g, '');
  if (!/^[0-9a-f]+$/i.test(digits) || digits.length > Math.ceil(bits / 4)) { return null; }
  const bytes = new Uint8Array(Math.ceil(bits / 8));
  const padded = digits.padStart(bytes.length * 2, '0');
  for (let i = 0; i < bytes.length; i++) {
    bytes[i] = parseInt(padded.slice(padded.length - 2 * (i + 1), padded.length - 2 * i), 16);
  }
  return toBase64(bytes);
}

export function RegistersView() {
  const d = description();
  const connected = status().state === 'connected';
  const cpus = d?.cpus.filter(c => c.register_groups.length) ?? [];
  const [cpuId, setCpuId] = useState('');
  const cpu = cpus.find(c => c.id === cpuId) ?? cpus[0];
  const [closed, setClosed] = useState<Set<string>>(new Set());
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState('');
  const pauses = pauseCount();
  const all = registerValues();

  useEffect(() => { if (cpu && connected) { void refreshRegisters(cpu.id); } }, [cpu?.id, pauses, connected]);

  if (!connected || !cpu) { return <div className="run-empty"><p>Registers show here while an emulator is connected.</p></div>; }
  const current = all[cpu.id];
  const changed = current ? changedRegisters(current.values, current.previous) : new Set<string>();

  const commit = async (id: string, bits: number) => {
    const bytes = registerBytes(draft, bits);
    setEditing(null);
    if (bytes === null) { showError(`A ${bits}-bit register takes up to ${Math.ceil(bits / 4)} hex digits.`); return; }
    try { await cdp('Registers', 'Write', { cpu: cpu.id, register: id, value: { bytes } }); }
    catch (err) { showError(`Write ${id}: ${(err as Error).message}`); }
    void refreshRegisters(cpu.id);
  };

  return (
    <div className="regs">
      <div className="run-toolbar">
        {cpus.length > 1 && (
          <select className="select" value={cpu.id} onChange={e => setCpuId(e.target.value)} aria-label="CPU">
            {cpus.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        )}
        <span className="spacer" />
        <button className="action" title="Refresh" onClick={() => void refreshRegisters(cpu.id)}><Codicon name="refresh" /></button>
      </div>
      {!paused() && <div className="run-note muted">Running: values are a snapshot. Pause to step and edit.</div>}
      {cpu.register_groups.map(group => {
        const open = !closed.has(group.id);
        return (
          <div key={group.id}>
            <button className="regs-group" onClick={() => setClosed(s => { const n = new Set(s); if (open) { n.add(group.id); } else { n.delete(group.id); } return n; })}>
              <Codicon name={open ? 'chevron-down' : 'chevron-right'} /> {group.name}
            </button>
            {open && group.registers.map(r => (
              <div key={r.id} className={`regs-row${changed.has(r.id) ? ' changed' : ''}`} title={[r.aliases.join(', '), `${r.bits} bits`, r.writable ? 'double-click to edit' : 'read-only'].filter(Boolean).join(' · ')}
                onDoubleClick={() => { if (r.writable && paused()) { setEditing(r.id); setDraft(valueHex(current?.values[r.id], r.bits)); } }}
                onContextMenu={e => showContextMenu(e, [
                  { label: 'Copy Value', run: () => void navigator.clipboard?.writeText(valueHex(current?.values[r.id], r.bits)) },
                  { label: 'Show in Disassembly', disabled: r.bits > 64, run: () => showDisassembly(cpu.id, current?.values[r.id]?.u64 ?? 0) },
                  { label: 'Show in Memory', disabled: r.bits > 64, run: () => showMemory(cpu.code_space, current?.values[r.id]?.u64 ?? 0) },
                ])}>
                <span className="regs-name">{r.name}</span>
                {editing === r.id ? (
                  <input className="input regs-input" autoFocus value={draft} spellCheck={false}
                    onChange={e => setDraft(e.target.value)} onBlur={() => setEditing(null)}
                    onKeyDown={e => { if (e.key === 'Enter') { void commit(r.id, r.bits); } else if (e.key === 'Escape') { setEditing(null); } }} />
                ) : <code className="regs-value">{valueHex(current?.values[r.id], r.bits)}</code>}
              </div>
            ))}
          </div>
        );
      })}
    </div>
  );
}

/**
 * A CPU's registers docked in the Disassembly editor, as Code Designer's: one tab per register group, values in
 * upper-case hex grouped by 32 bits, changed ones picked out; double-click to edit while paused.
 */
export function RegisterPane({ cpu }: { cpu: Cpu }) {
  const connected = status().state === 'connected';
  const [groupId, setGroupId] = useState('');
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState('');
  const pauses = pauseCount();
  const current = registerValues()[cpu.id];
  const group = cpu.register_groups.find(g => g.id === groupId) ?? cpu.register_groups[0];

  useEffect(() => { if (connected) { void refreshRegisters(cpu.id); } }, [cpu.id, pauses, connected]);

  if (!group) { return null; }
  const changed = current ? changedRegisters(current.values, current.previous) : new Set<string>();
  const commit = async (id: string, bits: number) => {
    const bytes = registerBytes(draft, bits);
    setEditing(null);
    if (bytes === null) { showError(`A ${bits}-bit register takes up to ${Math.ceil(bits / 4)} hex digits.`); return; }
    try { await cdp('Registers', 'Write', { cpu: cpu.id, register: id, value: { bytes } }); }
    catch (err) { showError(`Write ${id}: ${(err as Error).message}`); }
    void refreshRegisters(cpu.id);
  };

  return (
    <div className="cd-regs">
      <div className="cd-tabs">
        {cpu.register_groups.map(g => (
          <button key={g.id} className={`cd-tab${g.id === group.id ? ' active' : ''}`} title={g.name} onClick={() => setGroupId(g.id)}>{g.id.toUpperCase()}</button>
        ))}
        <span className="spacer" />
        <button className="action" title="Refresh" onClick={() => void refreshRegisters(cpu.id)}><Codicon name="refresh" /></button>
      </div>
      <div className="cd-regs-head">{group.name}{paused() ? '' : ' · running, a snapshot'}</div>
      <div className="cd-regs-list">
        {group.registers.map(r => (
          <div key={r.id} className={`cd-reg${changed.has(r.id) ? ' changed' : ''}`}
            title={[r.aliases.join(', '), `${r.bits} bits`, r.writable ? 'double-click to edit' : 'read-only'].filter(Boolean).join(' · ')}
            onDoubleClick={() => { if (r.writable && paused()) { setEditing(r.id); setDraft(valueHex(current?.values[r.id], r.bits)); } }}
            onContextMenu={e => showContextMenu(e, [
              { label: 'Copy Value', run: () => void navigator.clipboard?.writeText(valueHex(current?.values[r.id], r.bits)) },
              { label: 'Show in Disassembly', disabled: r.bits > 64, run: () => showDisassembly(cpu.id, current?.values[r.id]?.u64 ?? 0) },
              { label: 'Show in Memory', disabled: r.bits > 64, run: () => showMemory(cpu.code_space, current?.values[r.id]?.u64 ?? 0) },
            ])}>
            <span className={`cd-reg-name ${operandTokens(r.name)[0]?.cls ?? ''}`}>{r.name}</span>
            {editing === r.id ? (
              <input className="input regs-input" autoFocus value={draft} spellCheck={false}
                onChange={e => setDraft(e.target.value)} onBlur={() => setEditing(null)}
                onKeyDown={e => { if (e.key === 'Enter') { void commit(r.id, r.bits); } else if (e.key === 'Escape') { setEditing(null); } }} />
            ) : <code className="cd-reg-value">{groupedHex(valueHex(current?.values[r.id], r.bits))}</code>}
          </div>
        ))}
      </div>
    </div>
  );
}

/** The loaded modules as a table (name, version, where their sections are), as Code Designer's Modules tab. */
export function ModulesTable() {
  const d = description();
  const list = modules();
  if (!list.length) { return <div className="run-empty"><p>No modules are loaded yet.</p></div>; }
  const size = (m: Module, name: string) => m.sections.find(s => s.name === name)?.range.length;
  return (
    <table className="cd-table">
      <thead><tr><th>Name</th><th>Version</th><th>CPU</th><th className="num">Text</th><th className="num">Text size</th><th className="num">Data</th><th className="num">BSS</th></tr></thead>
      <tbody>
        {list.map(m => {
          const text = m.sections.find(s => s.name === 'text') ?? m.sections[0];
          const cpu = d?.cpus.find(c => c.id === m.cpu);
          const digits = Math.max(4, Math.ceil((cpu?.address_bits ?? 32) / 4));
          return (
            <tr key={m.id} onClick={() => text && showDisassembly(m.cpu, text.range.address)} title={`${m.name} ${m.version}: show its code`}>
              <td className="cd-table-name">{m.name}</td>
              <td>{m.version}</td>
              <td>{m.cpu}</td>
              <td className="num cd-table-address">{text ? `0x${hex(text.range.address, digits).toUpperCase()}` : ''}</td>
              <td className="num">{size(m, 'text') ?? ''}</td>
              <td className="num">{size(m, 'data') ?? ''}</td>
              <td className="num">{size(m, 'bss') ?? ''}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/** A CDP reply, loaded again whenever its request changes, the target pauses or `refresh` changes. */
function useCdp<T>(service: string, method: string, request: Record<string, unknown>, refresh: number): { reply: T | null; failed: string } {
  const pauses = pauseCount();
  const [state, setState] = useState<{ reply: T | null; failed: string }>({ reply: null, failed: '' });
  const key = JSON.stringify(request);
  useEffect(() => {
    let live = true;
    cdp<T>(service, method, request)
      .then(reply => { if (live) { setState({ reply, failed: '' }); } })
      .catch((e: Error) => { if (live) { setState({ reply: null, failed: e.message }); } });
    return () => { live = false; };
  }, [service, method, key, pauses, refresh]);
  return state;
}

/** "waiting suspended" from THREAD_STATE_WAITING_SUSPENDED. */
function stateText(state: string): string {
  const s = state.replace(/^THREAD_STATE_/, '').toLowerCase().replace(/_/g, ' ');
  return s === 'unspecified' ? 'other' : s;
}

/** The OS's threads on a CPU, as Code Designer's Threads tab: click one to see its calls and go to its PC. */
export function ThreadsTable({ cpu, selected, onSelect, refresh }: { cpu: Cpu; selected: string | null; onSelect: (id: string) => void; refresh: number }) {
  const { reply, failed } = useCdp<{ threads: Thread[] }>('Threads', 'List', { cpu: cpu.id }, refresh);
  if (failed) { return <div className="run-empty"><p>Threads could not be read: {failed}</p></div>; }
  if (!reply) { return null; }
  if (!reply.threads.length) { return <div className="run-empty"><p>No threads yet: the {cpu.name} OS is not up.</p></div>; }
  const digits = Math.max(4, Math.ceil(cpu.address_bits / 4));
  const addr = (a: number) => `0x${hex(a, digits).toUpperCase()}`;
  return (
    <table className="cd-table">
      <thead><tr><th className="num">TID</th><th>Status</th><th>PC</th><th>SP</th><th className="num">Priority</th><th>Entry</th><th>Waiting for</th></tr></thead>
      <tbody>
        {reply.threads.map(t => (
          <tr key={t.id} className={`${t.id === selected ? 'selected' : ''}${t.state === 'THREAD_STATE_RUNNING' ? ' running' : ''}`}
            onClick={() => { onSelect(t.id); showDisassembly(cpu.id, t.pc); }} title={`Thread ${t.id}: show its calls and go to its PC`}>
            <td className="num">{t.id}</td>
            <td className={`cd-thread-state ${t.state.replace(/^THREAD_STATE_/, '').toLowerCase()}`}>{stateText(t.state)}</td>
            <td className="cd-table-address">{addr(t.pc)}</td>
            <td className="cd-table-address">{addr(t.sp)}</td>
            <td className="num">{t.priority}</td>
            <td className="cd-table-address">{addr(t.entry)}</td>
            <td>{t.wait}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** The calls a thread (or the CPU as it is now) is in, innermost first, as Code Designer's Call Stack tab. */
export function CallStackTable({ cpu, thread, onClear, refresh }: { cpu: Cpu; thread: string | null; onClear: () => void; refresh: number }) {
  const d = description();
  const { reply, failed } = useCdp<{ frames: StackFrame[] }>('Threads', 'CallStack', { cpu: cpu.id, thread: thread ?? '' }, refresh);
  const digits = Math.max(4, Math.ceil(cpu.address_bits / 4));
  const space = cpu.code_space;
  const key = (a: number) => (d ? labelAddress(d, space, a) : a);
  // The function's own label, else the emulator's symbol for it; with no function, the nearest label to the PC.
  const name = (f: StackFrame) => {
    if (f.function !== null && f.function !== undefined) {
      const fn = labelAt(space, key(f.function))?.name || f.function_name || `sub_${hex(f.function, 8).toUpperCase()}`;
      return f.pc > f.function ? `${fn}+0x${(f.pc - f.function).toString(16)}` : fn;
    }
    const near = labelNear(space, key(f.pc));
    return near ? labelText(near) : '—';
  };
  return (
    <>
      <div className="cd-tools-note">
        {thread === null
          ? `Where the ${cpu.name} is now`
          : <>Thread {thread} · <button className="link-button" onClick={onClear}>show where the CPU is now</button></>}
      </div>
      {failed
        ? <div className="run-empty"><p>The stack could not be walked: {failed}</p></div>
        : reply && (
          <table className="cd-table">
            <thead><tr><th className="num">#</th><th>PC</th><th>Function</th><th>SP</th><th className="num">Frame</th></tr></thead>
            <tbody>
              {!reply.frames.length && <tr><td colSpan={5} className="muted">No stack frames.</td></tr>}
              {reply.frames.map((f, i) => (
                <tr key={`${i}:${f.pc}`} onClick={() => showDisassembly(cpu.id, f.pc)} title="Go to this call">
                  <td className="num">{i}</td>
                  <td className="cd-table-address">0x{hex(f.pc, digits).toUpperCase()}</td>
                  <td className="cd-table-name">{name(f)}</td>
                  <td className="cd-table-address">0x{hex(f.sp, digits).toUpperCase()}</td>
                  <td className="num">{f.frame_size || ''}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
    </>
  );
}

/** Breakpoints and watchpoints, or only one of the two (`only`). */
/** Memory watchpoints, as Code Designer's Watches tab: where, which accesses, hits; click one to show its memory. */
export function WatchesTable() {
  const d = description();
  const pauses = pauseCount();
  const list = breakpoints().filter(b => b.kind !== 'BREAKPOINT_KIND_EXECUTE');
  useEffect(() => { void refreshBreakpoints(); }, [pauses]);
  if (!list.length) {
    return <div className="run-empty"><p>No watches. Right-click an instruction and Add Watch, or right-click memory to break on reads and writes.</p></div>;
  }
  return (
    <>
      <div className="cd-tools-note">
        <button className="link-button" onClick={() => void Promise.all(list.map(b => removeBreakpoint(b.id)))}>Clear all</button>
      </div>
      <table className="cd-table">
        <thead><tr><th /><th>CPU</th><th>Range</th><th>Condition</th><th className="num">Hits</th><th /></tr></thead>
        <tbody>
          {list.map(b => {
            const cpu = d?.cpus.find(c => c.id === b.cpu);
            const digits = Math.max(4, Math.ceil((cpu?.address_bits ?? 32) / 4));
            const end = b.address.address + Math.max(1, b.length);
            const kind = b.kind.replace('BREAKPOINT_KIND_', '').toLowerCase();
            return (
              <tr key={b.id} className={b.enabled ? '' : 'disabled'} onClick={() => showMemory(b.address.space, b.address.address)} title="Show this memory">
                <td><input type="checkbox" checked={b.enabled} onClick={e => e.stopPropagation()} onChange={e => void setBreakpointEnabled(b.id, e.target.checked)} aria-label="Enabled" /></td>
                <td>{b.cpu}</td>
                <td className="cd-table-address">0x{hex(b.address.address, digits).toUpperCase()}–0x{hex(end, digits).toUpperCase()}</td>
                <td>{kind === 'access' ? 'read/write' : kind}{b.condition ? ` if ${b.condition}` : ''}</td>
                <td className="num">{b.hits}</td>
                <td><button className="action" title="Remove" onClick={e => { e.stopPropagation(); void removeBreakpoint(b.id); }}><Codicon name="trash" /></button></td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </>
  );
}

/** What a reference is, from the instruction there: a call, a jump or branch, a pointer, or half of a lui pair. */
function refKind(i: Instruction, target: number): string {
  if (i.flow === 'INSTRUCTION_FLOW_CALL') { return 'call'; }
  if (i.flow === 'INSTRUCTION_FLOW_BRANCH' || i.flow === 'INSTRUCTION_FLOW_JUMP') { return 'jump'; }
  const bytes = fromBase64(i.bytes);
  const word = bytes.length === 4 ? (bytes[0] | (bytes[1] << 8) | (bytes[2] << 16) | (bytes[3] << 24)) >>> 0 : -1;
  return word === target >>> 0 ? 'pointer' : 'address';
}

/** Rows a References list disassembles and shows, at most. */
const MAX_REF_ROWS = 200;

/**
 * What refers to an address, as Code Designer's cross-references: calls, jumps, pointers and lui pairs that build
 * it, found in the region being searched, each with its instruction and the function it is in. Click one to go there.
 */
export function ReferencesTable({ cpu, target, range }: { cpu: Cpu; target: number; range: { start: number; length: number; name: string } }) {
  const d = description();
  const [state, setState] = useState<{ found: number[]; done: boolean; error?: string; truncated?: boolean }>({ found: [], done: false });
  const [rows, setRows] = useState<Map<number, Instruction>>(new Map());
  useEffect(() => {
    setRows(new Map());
    setState({ found: [], done: false });
    return runSearch({
      cpu: cpu.id, space: cpu.code_space, range, mode: 'refs', query: `0x${target.toString(16)}`, instructionSize: 4,
      label: () => '', comment: () => '', labels: [], serverSearch: false,
    }, s => setState({ found: s.matches, done: s.done, error: s.error, truncated: s.truncated }));
  }, [cpu.id, target, range.start, range.length]);
  // Each reference's instruction, a few requests at a time.
  useEffect(() => {
    if (!state.done || !state.found.length) { return; }
    let live = true;
    const todo = state.found.slice(0, MAX_REF_ROWS);
    let next = 0;
    const got = new Map<number, Instruction>();
    const worker = async () => {
      while (live && next < todo.length) {
        const at = todo[next++];
        try {
          const reply = await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', { cpu: cpu.id, address: { space: cpu.code_space, address: at }, count: 1 });
          if (reply.instructions[0]) { got.set(at, reply.instructions[0]); }
        } catch { /* shown without its instruction */ }
      }
    };
    void Promise.all(Array.from({ length: 4 }, worker)).then(() => { if (live) { setRows(new Map(got)); } });
    return () => { live = false; };
  }, [state.done, state.found]);
  const digits = Math.max(4, Math.ceil(cpu.address_bits / 4));
  const key = (a: number) => (d ? labelAddress(d, cpu.code_space, a) : a);
  const name = (a: number) => { const near = labelNear(cpu.code_space, key(a)); return near ? labelText(near) : ''; };
  const targetName = labelAt(cpu.code_space, key(target))?.name;
  const head = state.error ? state.error
    : !state.done ? `Finding what refers to 0x${hex(target, digits).toUpperCase()} in ${range.name}…`
      : `${state.found.length}${state.truncated ? '+' : ''} reference${state.found.length === 1 ? '' : 's'} to ${targetName ?? `0x${hex(target, digits).toUpperCase()}`} in ${range.name}`
        + (state.found.length > MAX_REF_ROWS ? ` (the first ${MAX_REF_ROWS} shown)` : '');
  return (
    <>
      <div className="cd-tools-note">{head}</div>
      {state.done && state.found.length > 0 && (
        <table className="cd-table">
          <thead><tr><th>Address</th><th>Kind</th><th>Instruction</th><th>In</th></tr></thead>
          <tbody>
            {state.found.slice(0, MAX_REF_ROWS).map(a => {
              const i = rows.get(a);
              return (
                <tr key={a} onClick={() => showDisassembly(cpu.id, a)} title="Go to this reference">
                  <td className="cd-table-address">0x{hex(a, digits).toUpperCase()}</td>
                  <td>{i ? refKind(i, target) : ''}</td>
                  <td>{i ? `${i.mnemonic} ${i.operands}` : ''}</td>
                  <td className="cd-table-name">{name(a)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </>
  );
}

export function BreakpointsView({ only }: { only?: 'execute' | 'memory' } = {}) {
  const list = breakpoints().filter(b => !only || (b.kind === 'BREAKPOINT_KIND_EXECUTE') === (only === 'execute'));
  const connected = status().state === 'connected';
  const d = description();
  const pauses = pauseCount();
  useEffect(() => { void refreshBreakpoints(); }, [connected, pauses]);
  if (!connected) { return <div className="run-empty"><p>Breakpoints show here while an emulator is connected.</p></div>; }
  if (!list.length) {
    return <div className="run-empty"><p>No breakpoints. Click the margin in Disassembly, or right-click memory to break on reads and writes.</p></div>;
  }
  return (
    <div className="bps">
      {list.map(b => {
        const cpu = d?.cpus.find(c => c.id === b.cpu);
        const digits = Math.max(4, Math.ceil((cpu?.address_bits ?? 32) / 4));
        const kind = b.kind.replace('BREAKPOINT_KIND_', '').toLowerCase();
        return (
          <div key={b.id} className={`bps-row${b.enabled ? '' : ' disabled'}`}
            onDoubleClick={() => (kind === 'execute' ? showDisassembly(b.cpu, b.address.address) : showMemory(b.address.space, b.address.address))}>
            <input type="checkbox" checked={b.enabled} onChange={e => void setBreakpointEnabled(b.id, e.target.checked)} aria-label="Enabled" />
            <Codicon name={kind === 'execute' ? 'debug-breakpoint' : 'eye'} />
            <span className="bps-where">
              {kind === 'execute' ? '' : `${kind} `}<code>{hex(b.address.address, digits)}</code>
              {b.length > 1 && kind !== 'execute' ? <span className="muted"> +{b.length}</span> : null}
              <span className="muted"> {b.cpu}{b.action === 'BREAKPOINT_ACTION_LOG' ? ' · log' : ''}</span>
            </span>
            <span className="muted bps-hits" title="Hits">{b.hits}</span>
            <button className="action" title="Remove" onClick={() => void removeBreakpoint(b.id)}><Codicon name="close" /></button>
          </div>
        );
      })}
    </div>
  );
}

function RegionRow({ space, region, depth, digits }: { space: string; region: Region; depth: number; digits: number }) {
  const [open, setOpen] = useState(false);
  const mapped = coverageText(coverage(region));
  const nested = region.children.length > 0 || region.io_registers.length > 0;
  return (
    <>
      <div className="map-row" style={{ paddingLeft: 20 + depth * 12 }}
        title={[region.description, region.view, region.mirror_of ? `mirror of ${region.mirror_of.space}` : '', mapped].filter(Boolean).join(' · ')}
        onClick={() => showMemory(space, region.start)}
        onContextMenu={e => showContextMenu(e, [
          { label: 'Show in Memory', run: () => showMemory(space, region.start) },
          { label: 'Trace Accesses', disabled: !canTrace(space), run: () => showAccessTrace({ space, address: region.start, length: region.length, name: region.name }) },
        ])}>
        {nested ? (
          <button className="map-twisty" onClick={e => { e.stopPropagation(); setOpen(!open); }}><Codicon name={open ? 'chevron-down' : 'chevron-right'} /></button>
        ) : <span className="map-twisty" />}
        <span className="map-name">{region.name}</span>
        {mapped && <span className="map-count muted">{coverage(region).registers}</span>}
        <code className="map-range muted">{hex(region.start, digits)}</code>
      </div>
      {open && region.children.map(c => <RegionRow key={c.id} space={space} region={c} depth={depth + 1} digits={digits} />)}
      {open && region.io_registers.map(r => <RegisterRow key={r.address} space={space} register={r} depth={depth + 1} digits={digits} />)}
    </>
  );
}

function RegisterRow({ space, register, depth, digits }: { space: string; register: IoRegister; depth: number; digits: number }) {
  const fields = register.fields.map(f => f.name).join(' ');
  return (
    <div className="map-row map-register" style={{ paddingLeft: 36 + depth * 12 }}
      title={[register.description, `${register.bits}-bit`, fields].filter(Boolean).join(' · ')}
      onClick={() => showMemory(space, register.address)}
      onContextMenu={e => showContextMenu(e, [
        { label: 'Show in Memory', run: () => showMemory(space, register.address) },
        { label: 'Trace Accesses', disabled: !canTrace(space), run: () => showAccessTrace({ space, address: register.address, length: Math.max(1, Math.ceil(register.bits / 8)), name: register.name }) },
      ])}>
      <Codicon name="symbol-field" />
      <span className="map-name">{register.name}</span>
      <code className="map-range muted">{hex(register.address, digits)}</code>
    </div>
  );
}

export function MemoryMapView() {
  const d = description();
  const [open, setOpen] = useState<Set<string>>(new Set());
  if (!d) { return <div className="run-empty"><p>The memory map shows here while an emulator is connected.</p></div>; }
  return (
    <div className="map">
      {d.spaces.map(s => {
        const digits = Math.max(4, Math.ceil(Math.log2(Math.max(2, s.base + s.size)) / 4));
        const isOpen = open.has(s.id);
        return (
          <div key={s.id}>
            <div className="map-row map-space" onClick={() => showMemory(s.id, 0)} title={`${s.id} · ${s.size.toLocaleString()} bytes${s.writable ? '' : ' · read-only'}`}>
              {s.regions.length ? (
                <button className="map-twisty" onClick={e => { e.stopPropagation(); setOpen(o => { const n = new Set(o); if (isOpen) { n.delete(s.id); } else { n.add(s.id); } return n; }); }}>
                  <Codicon name={isOpen ? 'chevron-down' : 'chevron-right'} />
                </button>
              ) : <span className="map-twisty" />}
              <Codicon name={s.kind === 'SPACE_KIND_CPU_BUS' ? 'symbol-namespace' : 'database'} />
              <span className="map-name">{s.name}</span>
            </div>
            {isOpen && s.regions.map(r => <RegionRow key={r.id} space={s.id} region={r} depth={1} digits={digits} />)}
          </div>
        );
      })}
    </div>
  );
}

/** The target's loaded modules: click one to see its code. */
export function ModulesView() {
  const d = description();
  if (!d) { return <div className="run-empty"><p>Loaded modules show here while an emulator is connected.</p></div>; }
  if (!hasCapability('modules')) { return <div className="run-empty"><p>This emulator does not list its modules.</p></div>; }
  const list = modules();
  if (!list.length) { return <div className="run-empty"><p>No modules are loaded yet.</p></div>; }
  const labels = labelCount();
  return (
    <div className="map">
      {list.map(m => {
        const text = m.sections.find(s => s.name === 'text') ?? m.sections[0];
        const cpu = d.cpus.find(c => c.id === m.cpu);
        const digits = Math.max(4, Math.ceil((cpu?.address_bits ?? 32) / 4));
        const sizes = m.sections.map(s => `${s.name} ${s.range.length.toLocaleString()} bytes`).join(' · ');
        return (
          <div key={m.id} className="map-row map-space" title={`${m.name} ${m.version} on ${cpu?.name ?? m.cpu} · ${sizes}`}
            onClick={() => text && showDisassembly(m.cpu, text.range.address)}>
            <Codicon name="package" />
            <span className="map-name">{m.name} <span className="muted">{m.version}</span></span>
            {text && <code className="map-range muted">{hex(text.range.address, digits)}</code>}
          </div>
        );
      })}
      {labels > 0 && <div className="map-count muted run-note">{labels.toLocaleString()} labels</div>}
    </div>
  );
}

/** Asks for an address and sets an execution breakpoint there on the first CPU that can break. */
export async function promptBreakpoint(ask: (prompt: string) => Promise<string | undefined>): Promise<void> {
  const d = description();
  const cpu = d?.cpus.find(c => c.capabilities.length === 0 || c.capabilities.includes('breakpoints.exec'));
  if (!cpu) { showError('This emulator cannot set breakpoints.'); return; }
  const text = await ask(`Breakpoint address on ${cpu.name} (hex)`);
  if (!text) { return; }
  const address = parseAddress(text);
  if (address === null) { showError('Type the address in hex.'); return; }
  await toggleBreakpoint(cpu, address);
}
