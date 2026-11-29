// The Disassembly editor: a CPU's code as the emulator disassembles it (Code.Disassemble), following the
// program counter when paused. Click the margin to toggle a breakpoint, a branch target to go there (Back
// returns), right-click for Run to Here; the wheel and the keys scroll. Works for any ISA: instruction sizes
// come from the emulator, and scrolling up asks for the instructions before the top line.

import { Fragment, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { showContextMenu } from '../../platform/contextMenu';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { CdpError, cdp, description, hasCapability, paused, pauseCount, status } from './consoleService';
import { breakpoints, parseAddress, refreshBreakpoints, toggleBreakpoint } from './debugModel';
import { fromBase64, hex, type Cpu, type Instruction, type TargetDescription } from './cdp';
import { labelAt, labelNear, labelText } from './labels';

export const DISASSEMBLY = 'console.disassembly';
const ROW = 20;

/** Where the Disassembly editor should show next (set by other views: "Show in Disassembly"). */
export const disassemblyRequest = signal<{ cpu: string; address: number; serial: number } | null>(null);
let serial = 0;

export function showDisassembly(cpu?: string, address?: number): void {
  editors.openEditor({ typeId: DISASSEMBLY, resource: 'console-disassembly', title: 'Disassembly', icon: 'symbol-misc' });
  if (cpu !== undefined && address !== undefined) { disassemblyRequest.set({ cpu, address, serial: ++serial }); }
}

/**
 * Where labels for a CPU's code addresses are kept: a memory space's addresses wrap at its size (IOP RAM's mirrors,
 * KSEG addresses), so a label at an offset names every alias of it.
 */
export function labelAddress(d: TargetDescription, spaceId: string, address: number): number {
  const space = d.spaces.find(s => s.id === spaceId);
  return space?.kind === 'SPACE_KIND_MEMORY' && space.size > 0 ? address % space.size : address;
}

function bytesHex(base64: string): string {
  return [...fromBase64(base64)].map(b => b.toString(16).padStart(2, '0')).join(' ');
}

function Disassembly() {
  const d = description();
  const connected = status().state === 'connected';
  const cpus = (d?.cpus ?? []).filter(c => hasCapability('code.disassemble', c.id));
  const [cpuId, setCpuId] = useState<string>('');
  const cpu: Cpu | undefined = cpus.find(c => c.id === cpuId) ?? cpus[0];
  const [top, setTop] = useState<number | null>(null);
  const [lines, setLines] = useState<Instruction[]>([]);
  const [rows, setRows] = useState(30);
  const [follow, setFollow] = useState(true);
  const [problem, setProblem] = useState<string | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const [goto, setGoto] = useState('');
  const history = useRef<number[]>([]);
  // A request ("Show in Disassembly") was shown: the CPU change it made must not jump to the PC.
  const requested = useRef(false);
  const host = useRef<HTMLDivElement>(null);
  const p = paused();
  const pc = cpu ? p?.pcs[cpu.id] : undefined;
  const pauses = pauseCount();
  const request = disassemblyRequest();

  // How many rows fit.
  useLayoutEffect(() => {
    const el = host.current;
    if (!el) { return; }
    const fit = () => setRows(Math.max(5, Math.ceil(el.clientHeight / ROW) + 1));
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(el);
    return () => observer.disconnect();
  }, [connected]);

  // A request from elsewhere ("Show in Disassembly").
  useEffect(() => {
    if (!request) { return; }
    requested.current = true;
    setCpuId(request.cpu);
    setFollow(false);
    setTop(request.address);
    setSelected(request.address);
  }, [request?.serial]);

  // Following: the PC a third of the way down after each pause.
  useEffect(() => {
    if (follow && pc !== undefined) { void load(pc, Math.floor(rows / 3)); setSelected(null); }
  }, [pauses, follow, cpu?.id]);

  useEffect(() => { void refreshBreakpoints(); }, [connected]);

  // Opened while running: start at the CPU's program counter as it is now.
  useEffect(() => {
    if (!cpu || p || !follow || requested.current) { return; }
    const pcId = cpu.register_groups.flatMap(g => g.registers).find(r => r.kind === 'REGISTER_KIND_PROGRAM_COUNTER')?.id ?? 'pc';
    void cdp<{ values: Record<string, { u64?: number | null }> }>('Registers', 'Read', { cpu: cpu.id })
      .then(reply => { const now = reply.values[pcId]?.u64; if (typeof now === 'number') { void load(now, Math.floor(rows / 3)); } })
      .catch(() => {});
  }, [cpu?.id, connected]);

  // Loads `rows` lines starting `before` instructions above `address`.
  const load = async (address: number, before = 0) => {
    if (!cpu) { return; }
    try {
      const reply = await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', {
        cpu: cpu.id, address: { space: cpu.code_space, address }, count: rows + 2, before,
      });
      const start = Math.max(0, reply.instructions.findIndex(i => i.address >= address) - before);
      const shown = reply.instructions.slice(start);
      setLines(shown);
      setTop(shown[0]?.address ?? address);
      setProblem(shown.length ? null : 'Nothing can be read here.');
    } catch (err) {
      setLines([]);
      setProblem(err instanceof CdpError && err.unimplemented ? 'This CPU cannot be disassembled.' : (err as Error).message);
    }
  };

  useEffect(() => { if (top !== null) { void load(top); } }, [rows, cpu?.id, top === null]);

  const scrollBy = (count: number) => {
    setFollow(false);
    if (!lines.length) { return; }
    if (count > 0) { void load(lines[Math.min(count, lines.length - 1)].address); }
    else { void load(lines[0].address, -count); }
  };

  const go = (address: number) => {
    if (top !== null) { history.current.push(top); }
    setFollow(false);
    setSelected(address);
    void load(address, 3);
  };

  const runTo = async (address: number) => {
    try { await cdp('Execution', 'RunTo', { cpu: cpu!.id, address }); }
    catch (err) { showError(`Run to: ${err instanceof CdpError && err.unimplemented ? 'not supported here' : (err as Error).message}`); }
  };

  if (!connected || !d) { return <div className="editor-message">No emulator is connected. Start one from Run and Debug.</div>; }
  if (!cpu) { return <div className="editor-message">This emulator does not disassemble.</div>; }

  const labelKey = (a: number) => labelAddress(d, cpu.code_space, a);
  const targetName = (a: number) => { const near = labelNear(cpu.code_space, labelKey(a)); return near && labelText(near); };
  // Labelled lines take a row for their label, so fewer instructions fit.
  let used = 0;
  const shown = lines.filter(line => {
    used += labelAt(cpu.code_space, labelKey(line.address)) ? 2 : 1;
    return used <= rows + 1;
  });
  const marks = new Map(breakpoints().filter(b => b.kind === 'BREAKPOINT_KIND_EXECUTE' && b.cpu === cpu.id).map(b => [b.address.address, b]));
  const digits = Math.max(4, Math.ceil(cpu.address_bits / 4));

  return (
    <div className="disasm">
      <div className="disasm-toolbar">
        <select className="select" value={cpu.id} onChange={e => { requested.current = false; setCpuId(e.target.value); setFollow(true); }} aria-label="CPU">
          {cpus.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
        </select>
        <button className="action" title="Back" disabled={!history.current.length} onClick={() => { const a = history.current.pop(); if (a !== undefined) { setFollow(false); void load(a); } }}>
          <Codicon name="arrow-left" />
        </button>
        <button className={`action${follow ? ' checked' : ''}`} title="Follow the program counter" onClick={() => { requested.current = false; setFollow(true); if (pc !== undefined) { void load(pc, Math.floor(rows / 3)); } }}>
          <Codicon name="debug-stackframe-focused" />
        </button>
        <input className="input disasm-goto" placeholder="Go to address…" value={goto} spellCheck={false}
          onChange={e => setGoto(e.target.value)}
          onKeyDown={e => {
            if (e.key !== 'Enter') { return; }
            const a = parseAddress(goto);
            if (a === null) { info('Type an address in hex (0x… or plain digits).'); return; }
            go(a);
          }} />
        <span className="muted">{cpu.isa}{p ? '' : ' · running'}</span>
      </div>
      {problem && <div className="disasm-problem">{problem}</div>}
      <div className="disasm-lines" ref={host} tabIndex={0}
        onWheel={e => scrollBy(Math.sign(e.deltaY) * 3)}
        onKeyDown={e => {
          const keys: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, PageDown: rows - 2, PageUp: -(rows - 2) };
          if (keys[e.key]) { e.preventDefault(); scrollBy(keys[e.key]); }
          if (e.key === 'F9' && selected !== null) { e.preventDefault(); void toggleBreakpoint(cpu, selected); }
        }}>
        {shown.map(line => {
          const mark = marks.get(line.address);
          const current = line.address === pc;
          const label = labelAt(cpu.code_space, labelKey(line.address));
          return (
            <Fragment key={line.address}>
            {label && (
              <div className="disasm-row disasm-label" title={`${label.detail ?? label.name} (${label.source})`}>
                <span className="disasm-gutter" />{label.name}:
              </div>
            )}
            <div className={`disasm-row${current ? ' current' : ''}${selected === line.address ? ' selected' : ''}${line.in_delay_slot ? ' delay' : ''}`}
              onClick={() => setSelected(line.address)}
              onContextMenu={e => showContextMenu(e, [
                { label: mark ? 'Remove Breakpoint' : 'Add Breakpoint', keybinding: 'F9', run: () => void toggleBreakpoint(cpu, line.address) },
                { label: 'Run to Here', disabled: !p || !hasCapability('execution.run-to', cpu.id), run: () => void runTo(line.address) },
                null,
                { label: 'Go to Target', disabled: line.target === null || line.target === undefined, run: () => go(line.target!) },
                null,
                { label: 'Copy Address', run: () => void navigator.clipboard?.writeText(hex(line.address, digits)) },
                { label: 'Copy Line', run: () => void navigator.clipboard?.writeText(`${hex(line.address, digits)}  ${line.text}`) },
              ])}>
              <span className="disasm-gutter" title={mark ? 'Remove breakpoint' : 'Add breakpoint'}
                onClick={e => { e.stopPropagation(); void toggleBreakpoint(cpu, line.address); }}>
                {mark && <span className={`disasm-bp${mark.enabled ? '' : ' disabled'}`} />}
                {current && <Codicon name="debug-stackframe" className="disasm-pc" />}
              </span>
              <span className="disasm-address">{hex(line.address, digits)}</span>
              <span className="disasm-bytes">{bytesHex(line.bytes)}</span>
              <span className={`disasm-mnemonic flow-${line.flow.replace('INSTRUCTION_FLOW_', '').toLowerCase()}`}>{line.mnemonic}</span>
              <span className="disasm-operands">
                {line.target !== null && line.target !== undefined
                  ? <OperandsWithTarget operands={line.operands} target={line.target} name={targetName(line.target)} onGo={go} />
                  : line.operands}
              </span>
            </div>
            </Fragment>
          );
        })}
      </div>
    </div>
  );
}

/** Operands with the branch target as a link. */
function OperandsWithTarget({ operands, target, name, onGo }: { operands: string; target: number; name?: string; onGo: (a: number) => void }) {
  const text = `0x${target.toString(16)}`;
  const at = operands.toLowerCase().lastIndexOf(text);
  const tag = name ? <span className="disasm-symbol"> &lt;{name}&gt;</span> : null;
  if (at < 0) { return <>{operands} <button className="link-button" onClick={e => { e.stopPropagation(); onGo(target); }}>→ {name ?? text}</button></>; }
  return (
    <>
      {operands.slice(0, at)}
      <button className="link-button disasm-target" title="Go to target" onClick={e => { e.stopPropagation(); onGo(target); }}>{operands.slice(at, at + text.length)}</button>
      {operands.slice(at + text.length)}
      {tag}
    </>
  );
}

export function renderDisassembly() {
  return <Disassembly />;
}
