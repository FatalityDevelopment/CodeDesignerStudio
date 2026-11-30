// The Access Trace editor: choose ranges (or "Trace Accesses" on a Memory Map row), record, stop, and read which
// instructions touched them, in order: the CPU, the function (from labels), load or store, the register (from
// Describe) and the value. Click a PC to see the code.

import { Codicon } from '../../base/Codicon';
import { showInputBox } from '../../platform/quickInput';
import { error as showError } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { description, hasCapability, status } from './consoleService';
import { hex } from './cdp';
import {
  addTraceRange, decodeAccess, namedFromNow, parseTraceRange, removeTraceRange, startTrace, stopTrace, traceRanges,
  traceRun, type TraceRange,
} from './accessTrace';
import { showDisassembly } from './disassemblyEditor';
import { showMemory } from './memoryEditor';

export const ACCESS_TRACE = 'console.accessTrace';
/** Rows drawn, at most (the rest are counted). */
const SHOWN = 5000;

export function showAccessTrace(range?: TraceRange): void {
  if (range) { addTraceRange(range); }
  editors.openEditor({ typeId: ACCESS_TRACE, resource: 'console-access-trace', title: 'Access Trace', icon: 'pulse' });
}

export async function promptTraceRange(): Promise<void> {
  const text = await showInputBox({ title: 'Trace accesses to: space, hex address, length', placeholder: 'iop 1f402016 3' });
  if (!text) { return; }
  const range = parseTraceRange(text);
  if (typeof range === 'string') { showError(range); return; }
  addTraceRange(range);
}

function AccessTrace() {
  const d = description();
  const connected = status().state === 'connected';
  const ranges = traceRanges();
  const run = traceRun();
  if (!connected || !d) { return <div className="editor-message">No emulator is connected. Start one from Run and Debug.</div>; }
  if (!hasCapability('trace.access')) { return <div className="editor-message">This emulator does not trace memory accesses.</div>; }
  const rows = run.records.slice(0, SHOWN).map(r => ({ r, a: decodeAccess(d, r) })).filter(x => x.a);
  const total = run.total ?? run.records.length;
  const guessed = run.records.filter(r => namedFromNow(run, r)).length;

  return (
    <div className="trace">
      <div className="trace-toolbar">
        {run.running
          ? <button className="button" onClick={() => void stopTrace()}><Codicon name="debug-stop" /> Stop</button>
          : <button className="button" disabled={!ranges.length} onClick={() => void startTrace()}><Codicon name="record" /> Record</button>}
        <button className="action" title="Add a range…" disabled={run.running} onClick={() => void promptTraceRange()}><Codicon name="add" /></button>
        <div className="trace-ranges">
          {ranges.length === 0 && <span className="muted">Add ranges here, or right-click a register or block in the Memory Map.</span>}
          {ranges.map(r => (
            <span key={`${r.space}:${r.address}:${r.length}`} className="trace-range" title={`${r.space} ${hex(r.address)}, ${r.length} bytes`}>
              {r.name}
              {!run.running && <button className="action" title="Remove" onClick={() => removeTraceRange(r)}><Codicon name="close" /></button>}
            </span>
          ))}
        </div>
        <span className="muted">
          {run.running ? 'Recording… play, then Stop.' : run.id ? `${total.toLocaleString()} access${total === 1 ? '' : 'es'}` : ''}
          {total > rows.length && !run.running ? ` (first ${rows.length.toLocaleString()} shown)` : ''}
        </span>
      </div>
      {run.error && <div className="disasm-problem">{run.error}</div>}
      {guessed > 0 && (
        <div className="trace-note">
          <Codicon name="warning" /> {guessed.toLocaleString()} record{guessed === 1 ? '' : 's'} ran in code no loaded
          module held (a module still starting, or the IOP rebooting). Modules changed while this was recording, so
          their functions, marked ?, are named from the code loaded now and may not be what ran.
        </div>
      )}
      <div className="trace-table">
        <div className="trace-row trace-head">
          <span>#</span><span>CPU</span><span>PC</span><span>Function</span><span /><span>Register</span><span>Address</span><span>Value</span>
        </div>
        {rows.map(({ r, a }) => (
          <div key={r.index} className={`trace-row${a!.write ? ' write' : ''}`}>
            <span className="muted">{r.index}</span>
            <span>{a!.cpu}</span>
            <button className="link-button" title="Show in Disassembly" onClick={() => showDisassembly(a!.cpu, a!.pc)}>{hex(a!.pc)}</button>
            {namedFromNow(run, r)
              ? <span className="trace-where muted" title="Named from the code loaded now, which may not be what ran">{a!.where ?? ''} ?</span>
              : <span className="trace-where" title={r.module ? `Ran in ${r.module}` : undefined}>{a!.where ?? ''}</span>}
            <span className={a!.write ? 'trace-store' : 'trace-load'}>{a!.write ? 'store' : 'load'}</span>
            <span>{a!.register ?? ''}</span>
            <button className="link-button" title="Show in Memory" onClick={() => showMemory(a!.space, a!.address)}>{hex(a!.address)}</button>
            <code>{a!.value}</code>
          </div>
        ))}
      </div>
    </div>
  );
}

export function renderAccessTrace() {
  return <AccessTrace />;
}
