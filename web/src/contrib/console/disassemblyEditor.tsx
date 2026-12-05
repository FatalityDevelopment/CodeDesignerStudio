// The Disassembly editor, laid out as Code Designer's: a toolbar (Regs, Debug Tools, Go To, Set PC, Back,
// Hints), a hex strip over the line in focus, the listing (address, word, label, mnemonic, operands, the
// emulator's hint comments), the CPU's registers docked on the right and the debug tools (breakpoints,
// modules) below. A CPU's code as the emulator disassembles it (Code.Disassemble), following the program
// counter when paused. Click the margin to toggle a breakpoint, a branch target to go there (Back returns),
// right-click for Run to Here; the wheel and the keys scroll. Works for any ISA: instruction sizes come from
// the emulator, and scrolling up asks for the instructions before the top line.

import { showAddressHistory } from './snapshotManager';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { effect, signal } from '../../base/signals';
import { showContextMenu } from '../../platform/contextMenu';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { CdpError, cdp, description, hasCapability, paused, pauseCount, status } from './consoleService';
import { addWatchpoint, asciiOf, breakpoints, codeAddressProblem, parseAddress, refreshBreakpoints, refreshRegisters, removeBreakpoint, toggleBreakpoint } from './debugModel';
import { SEARCH_MODES, searchRange, type SearchMode } from './disasmSearch';
import { runSearch, type SearchState } from './disasmSearchRun';
import { fromBase64, hex, type Cpu, type Instruction } from './cdp';
import { labelAddress, labelAt, labelNear, labelsIn, labelText } from './labels';
import { branchDistance, commentTokens, operandTokens, selectedBranch, type Token } from './disasmText';
import { BreakpointsView, CallStackTable, ModulesTable, ReferencesTable, RegisterPane, ThreadsTable, WatchesTable, registerBytes } from './debugViews';
import { LABEL_SPACE, entryAt, setDataFormat, setUserLabel, signatureOf, userFormats, userLabelAt } from './labelSets';
import { liveValueAt } from './liveLabels';
import { showLabelManager } from './labelManager';
import { AddressEditor } from './addressEditor';
import { typeOf } from './labelModel';
import { DATA_KINDS, applyFormats, formatAt, pointerText, type DataKind } from './dataFormat';
import { showInputBox, showQuickPick } from '../../platform/quickInput';
import { showMemory } from './memoryEditor';

export const DISASSEMBLY = 'console.disassembly';
const ROW = 20;
/** Bytes per hex strip row, and its rows. */
const STRIP = 16;
const STRIP_ROWS = 3;

/** Where the Disassembly editor should show next (set by other views: "Show in Disassembly"). */
export const disassemblyRequest = signal<{ cpu: string; address: number; serial: number; follow?: boolean } | null>(null);
let serial = 0;

export function showDisassembly(cpu?: string, address?: number): void {
  editors.openEditor({ typeId: DISASSEMBLY, resource: 'console-disassembly', title: 'Disassembly', icon: 'symbol-misc' });
  if (cpu !== undefined && address !== undefined) { disassemblyRequest.set({ cpu, address, serial: ++serial }); }
}

/** VS Code's setting: when the debugger stops, the editor showing where comes forward. */
export const FOCUS_ON_BREAK_SETTING = 'debug.focusEditorOnBreak';

/** Pauses that bring Disassembly forward at the stopped CPU's PC (a pause you asked for or a step does not). */
const REVEAL_REASONS = /BREAKPOINT|WATCHPOINT|EXCEPTION|RUN_TO/;

/**
 * Brings Disassembly forward at the program counter whenever a breakpoint, watchpoint, exception or Run to Here
 * stops the target, following it from there (as VS Code opens the source line a breakpoint stopped on).
 */
export function revealOnBreak(enabled: () => boolean): void {
  let seen = pauseCount();
  effect(() => {
    const n = pauseCount();
    const p = paused();
    if (n === seen || !p) { return; }
    seen = n;
    if (!REVEAL_REASONS.test(p.reason) || !enabled()) { return; }
    const cpu = p.cpu && p.pcs[p.cpu] !== undefined ? p.cpu : Object.keys(p.pcs)[0];
    if (cpu === undefined || p.pcs[cpu] === undefined) { return; }
    editors.openEditor({ typeId: DISASSEMBLY, resource: 'console-disassembly', title: 'Disassembly', icon: 'symbol-misc' });
    disassemblyRequest.set({ cpu, address: p.pcs[cpu], serial: ++serial, follow: true });
  });
}

type HintLevel = 'full' | 'addresses' | 'off';
const HINT_WIRE: Record<HintLevel, string> = { full: 'HINT_LEVEL_FULL', addresses: 'HINT_LEVEL_ADDRESSES', off: 'HINT_LEVEL_NONE' };

/** Per-viewer layout choices, kept across sessions. */
function stored<T extends string>(key: string, fallback: T): T {
  try { return (localStorage.getItem(`disasm.${key}`) as T | null) ?? fallback; } catch { return fallback; }
}
function store(key: string, value: string): void {
  try { localStorage.setItem(`disasm.${key}`, value); } catch { /* private window */ }
}

/** An instruction's bytes as Code Designer shows them: one word in the CPU's byte order when 2 or 4 bytes. */
function wordText(base64: string, bigEndian: boolean): string {
  const bytes = [...fromBase64(base64)];
  if (bytes.length !== 2 && bytes.length !== 4) { return bytes.map(b => hex(b, 2)).join(' ').toUpperCase(); }
  const ordered = bigEndian ? bytes : bytes.reverse();
  return ordered.map(b => hex(b, 2)).join('').toUpperCase();
}

/** Whether a value looks like an address in one of the target's spaces (for colouring hints). */
function looksLikeAddress(value: number): boolean {
  const d = description();
  return !!d?.spaces.some(s => s.kind === 'SPACE_KIND_CPU_BUS' && s.regions.some(r => r.kind !== 'REGION_KIND_IO' && value >= r.start && value < r.start + r.length && r.length >= 0x10000));
}

/** Comment tokens, with addresses a label names shown by that name (the address in the tooltip). */
function Tokens({ tokens, nameOf }: { tokens: Token[]; nameOf?: (value: number) => string | undefined }) {
  return <>{tokens.map((t, i) => {
    const name = nameOf && t.cls === 'dis-c-address' ? nameOf(Number.parseInt(t.text.slice(-8), 16)) : undefined;
    if (name) { return <span key={i} className="dis-c-label" title={t.text}>{name}</span>; }
    return t.cls ? <span key={i} className={t.cls}>{t.text}</span> : t.text;
  })}</>;
}

/** How far past a label an address in a hint is still named by it ("sceCdRead+0x14"): data addresses further on
 *  belong to something else more often than not. */
const HINT_LABEL_REACH = 0x100;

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
  const [hints, setHints] = useState<HintLevel>(() => stored('hints', 'full'));
  const [showRegs, setShowRegs] = useState(() => stored('regs', 'on') === 'on');
  const [showTools, setShowTools] = useState(() => stored('tools', 'on') === 'on');
  const [panel, setPanel] = useState<'goto' | 'setpc' | null>(null);
  const [panelText, setPanelText] = useState('');
  // The PC as Set PC left it, until the next pause reports it.
  const [pcSet, setPcSet] = useState<{ pauses: number; address: number } | null>(null);
  const history = useRef<number[]>([]);
  // A request ("Show in Disassembly") was shown: the CPU change it made must not jump to the PC.
  const requested = useRef(false);
  const host = useRef<HTMLDivElement>(null);
  // Loads in flight: only the latest one's reply is shown (replies can arrive out of order).
  const loads = useRef(0);
  // Search (Code Designer's search panel): its bar, mode and text, what it found, and the match shown.
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchMode, setSearchMode] = useState<SearchMode>(() => stored('searchMode', 'text'));
  const [searchQuery, setSearchQuery] = useState('');
  const [search, setSearch] = useState<SearchState | null>(null);
  const [searchScope, setSearchScope] = useState('');
  const [searchAt, setSearchAt] = useState<number | null>(null);
  // What the results are for ("ee|text|jal"), so Enter steps through them until the search changes.
  const searchKey = useRef('');
  // The address the References tab shows what refers to; `serial` brings the tab forward again.
  const [refs, setRefs] = useState<{ target: number; serial: number } | null>(null);
  // The address the Address Editor is open on.
  const [editAt, setEditAt] = useState<number | null>(null);
  // Your data formats, and the bytes under the loaded lines when one touches them (kept with the lines read for).
  const formats = userFormats();
  const [dataBytes, setDataBytes] = useState<{ lines: Instruction[]; start: number; bytes: Uint8Array } | null>(null);
  useEffect(() => {
    if (!cpu || !lines.length) { setDataBytes(null); return; }
    const first = lines[0].address;
    const last = lines[lines.length - 1].address + 4;
    const touching = formats.filter(f => f.space === cpu.code_space && f.address < last && f.address + f.length > first);
    if (!touching.length) { setDataBytes(null); return; }
    // From the first format's start (a .qword may begin above the window), and on a little for strings to end.
    const start = Math.min(first, ...touching.map(f => f.address));
    const length = last - start + 256;
    let live = true;
    const read = lines;
    cdp<{ data: string }>('Memory', 'Read', { range: { space: cpu.code_space, address: start, length }, peek: true })
      .then(reply => { if (live) { setDataBytes({ lines: read, start, bytes: fromBase64(reply.data) }); } })
      .catch(() => { if (live) { setDataBytes(null); } });
    return () => { live = false; };
  }, [lines, formats, cpu?.id]);
  const cancelSearch = useRef<(() => void) | null>(null);
  useEffect(() => () => cancelSearch.current?.(), []);
  const p = paused();
  const pauses = pauseCount();
  const pc = cpu ? (pcSet?.pauses === pauses ? pcSet.address : p?.pcs[cpu.id]) : undefined;
  const request = disassemblyRequest();
  const hinting = !!cpu && hasCapability('code.hints', cpu.id);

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
    if (request.follow) {
      // A breakpoint stopped it: follow the PC of the CPU that stopped (the follow effect loads it).
      requested.current = false;
      setSelected(null);
      setFollow(true);
      if (request.cpu !== cpu?.id) { setCpuId(request.cpu); }
      else if (follow) { void load(request.address, Math.floor(rows / 3)); }
      return;
    }
    requested.current = true;
    setFollow(false);
    // The CPU shown: go there as a branch target does (Back returns). Another: switching loads at `top`.
    if (request.cpu === cpu?.id && top !== null) { go(request.address); return; }
    const other = d?.cpus.find(c => c.id === request.cpu);
    const refused = other && codeAddressProblem(other, d?.spaces.find(x => x.id === other.code_space), request.address);
    if (refused) { info(refused); return; }
    setCpuId(request.cpu);
    setTop(request.address);
    setSelected(request.address);
  }, [request?.serial]);

  // A breakpoint or watch of another CPU stopped it (the IOP's): show that CPU, at its PC.
  useEffect(() => {
    if (follow && p?.cpu && p.cpu !== cpu?.id && /BREAKPOINT|WATCHPOINT/.test(p.reason) && p.pcs[p.cpu] !== undefined) { setCpuId(p.cpu); }
  }, [pauses]);

  // Following: the PC a third of the way down after each pause.
  useEffect(() => {
    if (follow && pc !== undefined) { void load(pc, Math.floor(rows / 3)); setSelected(null); }
  }, [pauses, follow, cpu?.id]);

  useEffect(() => { void refreshBreakpoints(); }, [connected]);

  // Opened while running: start at the CPU's program counter as it is now.
  useEffect(() => {
    if (!cpu || p || !follow || requested.current) { return; }
    const asked = loads.current;
    void cdp<{ values: Record<string, { u64?: number | null }> }>('Registers', 'Read', { cpu: cpu.id })
      .then(reply => {
        // Not when anything was loaded since (a pause shows its PC).
        const now = reply.values[pcRegister(cpu)]?.u64;
        if (typeof now === 'number' && loads.current === asked) { void load(now, Math.floor(rows / 3)); }
      })
      .catch(() => {});
  }, [cpu?.id, connected]);

  // Loads `rows` lines starting `before` instructions above `address`.
  const load = async (address: number, before = 0) => {
    if (!cpu) { return; }
    const mine = ++loads.current;
    try {
      const reply = await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', {
        cpu: cpu.id, address: { space: cpu.code_space, address }, count: rows + 2, before,
        hints: hinting ? HINT_WIRE[hints] : undefined,
      });
      if (mine !== loads.current) { return; }
      const start = Math.max(0, reply.instructions.findIndex(i => i.address >= address) - before);
      const shown = reply.instructions.slice(start);
      setLines(shown);
      setTop(shown[0]?.address ?? address);
      setProblem(shown.length ? null : 'Nothing can be read here.');
    } catch (err) {
      if (mine !== loads.current) { return; }
      setLines([]);
      setProblem(err instanceof CdpError && err.unimplemented ? 'This CPU cannot be disassembled.' : (err as Error).message);
    }
  };

  useEffect(() => { if (top !== null) { void load(top); } }, [rows, cpu?.id, top === null, hints]);

  // A CPU with no program counter to follow (a memory dump) starts where its code does.
  useEffect(() => {
    if (!cpu || top !== null || requested.current || cpu.register_groups.length) { return; }
    const space = d?.spaces.find(x => x.id === cpu.code_space);
    const start = space && space.base <= 0x100000 && space.base + space.size > 0x100000 ? 0x100000 : space?.base ?? 0;
    setFollow(false);
    setTop(start);
  }, [cpu?.id]);

  const scrollBy = (count: number) => {
    setFollow(false);
    if (!lines.length) { return; }
    if (count > 0) { void load(lines[Math.min(count, lines.length - 1)].address); }
    else { void load(lines[0].address, -count); }
  };

  // Why the shown CPU should not go to an address (nothing is sent to the emulator then), or null.
  const refuse = (address: number): string | null => {
    if (!cpu) { return 'No CPU is shown.'; }
    return codeAddressProblem(cpu, d?.spaces.find(x => x.id === cpu.code_space), address);
  };

  const go = (address: number) => {
    const problem_ = refuse(address);
    if (problem_) { info(problem_); return; }
    if (top !== null) { history.current.push(top); }
    setFollow(false);
    setSelected(address);
    void load(address, 3);
  };

  const back = () => {
    const a = history.current.pop();
    if (a !== undefined) { setFollow(false); void load(a); }
  };

  const runTo = async (address: number) => {
    try { await cdp('Execution', 'RunTo', { cpu: cpu!.id, address }); }
    catch (err) { showError(`Run to: ${err instanceof CdpError && err.unimplemented ? 'not supported here' : (err as Error).message}`); }
  };

  const setPc = async (address: number) => {
    if (!cpu) { return; }
    const refused = refuse(address);
    if (refused) { info(refused); return; }
    const register = cpu.register_groups.flatMap(g => g.registers).find(r => r.id === pcRegister(cpu));
    const bytes = register && registerBytes(address.toString(16), register.bits);
    if (!register?.writable || !bytes) { showError('This CPU\'s program counter cannot be set.'); return; }
    try {
      await cdp('Registers', 'Write', { cpu: cpu.id, register: register.id, value: { bytes } });
      setPcSet({ pauses, address });
      void refreshRegisters(cpu.id);
      go(address);
    } catch (err) { showError(`Set PC: ${(err as Error).message}`); }
  };

  const submitPanel = () => {
    const a = parseAddress(panelText);
    if (a === null) { info('Type an address in hex (0x… or plain digits).'); return; }
    if (panel === 'setpc') { void setPc(a); } else { go(a); }
    setPanel(null);
  };

  if (!d) { return <div className="editor-message">No emulator is connected. Start one from Run and Debug, or open a memory dump (Run: Open Memory Dump…).</div>; }
  if (!cpu) { return <div className="editor-message">This emulator does not disassemble.</div>; }

  const labelKey = (a: number) => labelAddress(d, cpu.code_space, a);
  const targetName = (a: number) => { const near = labelNear(cpu.code_space, labelKey(a)); return near && labelText(near); };
  // Small values (counts, flags) are left as numbers although low memory holds them too.
  const hintName = (a: number) => {
    if (a < 0x10000) { return undefined; }
    const near = labelNear(cpu.code_space, labelKey(a), HINT_LABEL_REACH);
    return near ? labelText(near) : undefined;
  };
  // Words that look like addresses, named as branch targets are. Small numbers (counts, flags, zero) are left alone
  // although low RAM holds them too.
  const pointerComment = (value: number) => (value >= 0x10000 && looksLikeAddress(value) ? `→ ${targetName(value) || pointerText(value)}` : '');
  const display = applyFormats(lines, formats, cpu.code_space, dataBytes && dataBytes.lines === lines ? dataBytes : null, pointerComment);
  const shown = display.slice(0, rows + 1);
  const marks = new Map(breakpoints().filter(b => b.kind === 'BREAKPOINT_KIND_EXECUTE' && b.cpu === cpu.id).map(b => [b.address.address, b]));
  const digits = Math.max(4, Math.ceil(cpu.address_bits / 4));
  const focus = selected ?? pc ?? lines[0]?.address;
  const focusLine = display.find(l => l.address === focus);
  const focusLength = focusLine ? fromBase64(focusLine.bytes).length : 4;
  const branchSpan = selectedBranch(lines.find(l => l.address === selected));
  const canSetPc =!!p && !!cpu.register_groups.flatMap(g => g.registers).find(r => r.id === pcRegister(cpu))?.writable;

  const toggle = (key: string, value: boolean, set: (v: boolean) => void) => { set(value); store(key, value ? 'on' : 'off'); };

  // Instructions are this many bytes (a match inside one selects it).
  const instructionSize = (lines[0] && fromBase64(lines[0].bytes).length) || 4;
  const matches = search?.matches ?? [];
  // Whether a match falls in [address, address + size): the first match at or above it, by binary search.
  const hasMatch = (address: number, size: number) => {
    let lo = 0;
    let hi = matches.length;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (matches[mid] < address) { lo = mid + 1; } else { hi = mid; } }
    return lo < matches.length && matches[lo] < address + size;
  };
  const watchAt = (address: number) => breakpoints().find(b => b.kind !== 'BREAKPOINT_KIND_EXECUTE' && b.cpu === cpu.id && b.address.address === address);

  const showMatch = (address: number) => {
    const at = address - (address % instructionSize);
    setSearchAt(address);
    setFollow(false);
    setSelected(at);
    void load(at, 3);
  };

  const startSearch = () => {
    cancelSearch.current?.();
    searchKey.current = `${cpu.id}|${searchMode}|${searchQuery}`;
    setSearchAt(null);
    const range = searchRange(d, cpu.code_space, focus ?? 0);
    if (!range) {
      setSearch({ matches: [], progress: 1, done: true, error: 'Nothing here can be searched: go to code or RAM first.' });
      return;
    }
    setSearchScope(range.name);
    // The first match from where the listing is, once one is known (wrapping to the first when none is below).
    const from = focus ?? range.start;
    let shown = false;
    cancelSearch.current = runSearch({
      cpu: cpu.id, space: cpu.code_space, range, mode: searchMode, query: searchQuery, instructionSize,
      label: a => labelAt(cpu.code_space, labelKey(a))?.name ?? '',
      comment: i => (i.target !== null && i.target !== undefined ? targetName(i.target) ?? '' : ''),
      labels: labelsIn(cpu.code_space),
      serverSearch: hasCapability('code.search', cpu.id),
    }, state => {
      setSearch(state);
      if (shown || !state.matches.length) { return; }
      const after = state.matches.find(m => m >= from);
      if (after === undefined && !state.done) { return; }
      shown = true;
      showMatch(after ?? state.matches[0]);
    });
  };

  /** The next (1) or previous (-1) match, starting the search when it changed. */
  const stepMatch = (direction: 1 | -1) => {
    if (searchKey.current !== `${cpu.id}|${searchMode}|${searchQuery}` || !search) { startSearch(); return; }
    if (!matches.length) { return; }
    const index = searchAt === null ? -1 : matches.indexOf(searchAt);
    const next = index < 0
      ? (direction > 0 ? matches.findIndex(m => m > (focus ?? 0)) : matches.length - 1)
      : (index + direction + matches.length) % matches.length;
    showMatch(matches[next < 0 ? 0 : next]);
  };

  /** Shows the stretch at an address as data (Code Designer's B/H/W/F/D/Q), or as code again. */
  const formatAs = (address: number, kind: DataKind | null) => void setDataFormat(cpu.code_space, address, kind);
  const pickFormat = async (address: number) => {
    const formatted = formatAt(formats, cpu.code_space, address);
    const picked = await showQuickPick([
      ...DATA_KINDS.map(k => ({ label: `Format as ${k.label}`, keybinding: k.key, data: k.kind as DataKind | null })),
      ...(formatted ? [{ label: 'Show as Code', description: `clears the ${formatted.kind} format`, keybinding: 'A', data: null }] : []),
    ], `Show 0x${hex(address, digits).toUpperCase()} as`);
    if (picked) { formatAs(address, picked.data as DataKind | null); }
  };

  /** Lists what refers to an address in the References tab. */
  const findReferences = (address: number) => {
    setRefs({ target: address, serial: Date.now() });
    if (!showTools) { toggle('tools', true, setShowTools); }
  };

  /** Names an address (your label, saved with the workspace), or removes your name for it. */
  const editLabel = async (address: number) => {
    const key = labelKey(address);
    const own = userLabelAt(cpu.code_space, key);
    const shown = labelAt(cpu.code_space, key);
    const name = await showInputBox({
      title: `${own ? 'Rename your label' : 'Add a label'} at 0x${hex(address, digits).toUpperCase()}`,
      value: own?.name ?? shown?.name ?? '',
      placeholder: own ? 'New name, or empty to remove your label' : 'Name',
      validate: v => (/\s/.test(v.trim()) ? 'A label is one word: no spaces.' : undefined),
    });
    if (name === undefined) { return; }
    await setUserLabel(cpu.code_space, key, name);
  };

  const closeSearch = () => {
    cancelSearch.current?.();
    cancelSearch.current = null;
    searchKey.current = '';
    setSearch(null);
    setSearchAt(null);
    setSearchOpen(false);
    host.current?.focus();
  };

  const searchStatus = (() => {
    if (!search) { return ''; }
    if (search.error) { return search.error; }
    const n = `${matches.length}${search.truncated ? '+' : ''}`;
    if (!search.done) { return `Searching ${searchScope}… ${Math.round(search.progress * 100)}%${matches.length ? ` · ${n} found` : ''}`; }
    if (!matches.length) { return `No results in ${searchScope}`; }
    const index = searchAt === null ? -1 : matches.indexOf(searchAt);
    return `${index < 0 ? '–' : index + 1} of ${n} in ${searchScope}`;
  })();

  return (
    <div className="disasm cd">
      <div className="cd-toolbar">
        {cpus.length > 1 && (
          <select className="cd-tool" value={cpu.id} onChange={e => { requested.current = false; setCpuId(e.target.value); setFollow(true); }} aria-label="CPU">
            {cpus.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        )}
        <button className={`cd-tool${showRegs ? ' active' : ''}`} title="Show or hide the registers" onClick={() => toggle('regs', !showRegs, setShowRegs)}>
          <Codicon name="symbol-variable" /><span>Regs</span>
        </button>
        <button className={`cd-tool${showTools ? ' active' : ''}`} title="Show or hide breakpoints and modules" onClick={() => toggle('tools', !showTools, setShowTools)}>
          <Codicon name="tools" /><span>Debug Tools</span>
        </button>
        <button className={`cd-tool${panel === 'goto' ? ' active' : ''}`} title="Go to an address" onClick={() => { setPanel(panel === 'goto' ? null : 'goto'); setPanelText(''); }}>
          <Codicon name="arrow-right" /><span>Go To</span>
        </button>
        <button className="cd-tool" title="Label Manager: your label sets, structures and live values" onClick={() => showLabelManager()}>
          <Codicon name="tag" /><span>Labels</span>
        </button>
        <button className={`cd-tool${searchOpen ? ' active' : ''}`} title="Search the listing and memory (Ctrl+F)" onClick={() => (searchOpen ? closeSearch() : setSearchOpen(true))}>
          <Codicon name="search" /><span>Search</span>
        </button>
        {p && (
          <button className={`cd-tool${panel === 'setpc' ? ' active' : ''}`} title="Move the program counter" disabled={!canSetPc}
            onClick={() => { setPanel(panel === 'setpc' ? null : 'setpc'); setPanelText(selected !== null ? hex(selected, digits) : ''); }}>
            <Codicon name="debug-start" /><span>Set PC</span>
          </button>
        )}
        <button className="cd-tool" title="Back" disabled={!history.current.length} onClick={back}>
          <Codicon name="arrow-left" /><span>Back</span>
        </button>
        <button className={`cd-tool${follow ? ' active' : ''}`} title="Follow the program counter"
          onClick={() => { requested.current = false; setFollow(true); if (pc !== undefined) { void load(pc, Math.floor(rows / 3)); } }}>
          <Codicon name="debug-stackframe-focused" /><span>PC</span>
        </button>
        {hinting && (
          <select className="cd-tool" value={hints} title="Comment hints: everything, only addresses, calls and loads, or none"
            onChange={e => { const level = e.target.value as HintLevel; setHints(level); store('hints', level); }}>
            <option value="full">Hints: Full</option>
            <option value="addresses">Hints: Addresses</option>
            <option value="off">Hints: Off</option>
          </select>
        )}
        <span className="spacer" />
        <span className={`cd-state ${p ? 'paused' : 'live'}`}>{cpu.name} · {cpu.id.startsWith('dump-') ? 'memory dump' : p ? 'paused' : 'running'}</span>
      </div>
      {panel && (
        <div className="cd-panel">
          <input className="input" autoFocus placeholder={panel === 'setpc' ? 'New PC address (hex)' : 'Go to address (hex)'} value={panelText} spellCheck={false}
            onChange={e => setPanelText(e.target.value)}
            onKeyDown={e => { if (e.key === 'Enter') { submitPanel(); } else if (e.key === 'Escape') { setPanel(null); } }} />
          <button className="cd-tool" onClick={submitPanel}>{panel === 'setpc' ? 'Set PC' : 'Go'}</button>
          <button className="action" title="Close" onClick={() => setPanel(null)}><Codicon name="close" /></button>
        </div>
      )}
      {searchOpen && (
        <div className="cd-search">
          <div className="cd-search-input">
            <input className={`input${search?.error ? ' error' : ''}`} autoFocus spellCheck={false} value={searchQuery}
              placeholder={SEARCH_MODES.find(m => m.id === searchMode)!.placeholder}
              onChange={e => setSearchQuery(e.target.value)}
              onKeyDown={e => {
                if (e.key === 'Enter') { e.preventDefault(); stepMatch(e.shiftKey ? -1 : 1); }
                else if (e.key === 'Escape') { closeSearch(); }
              }} />
            {searchQuery && <button className="cd-search-clear" title="Clear" onClick={() => { setSearchQuery(''); cancelSearch.current?.(); setSearch(null); setSearchAt(null); }}><Codicon name="close" /></button>}
          </div>
          <div className="cd-search-modes">
            {SEARCH_MODES.map(m => (
              <button key={m.id} className={`cd-search-mode${m.id === searchMode ? ' active' : ''}`} title={m.title}
                onClick={() => { setSearchMode(m.id); store('searchMode', m.id); }}>{m.label}</button>
            ))}
          </div>
          <button className="cd-tool" title="Previous match (Shift+Enter)" disabled={!matches.length} onClick={() => stepMatch(-1)}><Codicon name="chevron-up" /></button>
          <button className="cd-tool" title="Next match (Enter)" disabled={!searchQuery} onClick={() => stepMatch(1)}><Codicon name="chevron-down" /></button>
          <span className={`cd-search-status${search?.error ? ' error' : ''}`} title={searchStatus}>{searchStatus}</span>
          <button className="action" title="Close (Escape)" onClick={closeSearch}><Codicon name="close" /></button>
        </div>
      )}
      {focus !== undefined && <HexStrip space={cpu.code_space} address={focus} length={focusLength} digits={digits} refresh={pauses} />}
      {problem && <div className="disasm-problem">{problem}</div>}
      <div className="cd-body">
        <div className="disasm-lines" ref={host} tabIndex={0}
          onWheel={e => scrollBy(Math.sign(e.deltaY) * 3)}
          onKeyDown={e => {
            const keys: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, PageDown: rows - 2, PageUp: -(rows - 2) };
            if (keys[e.key]) { e.preventDefault(); scrollBy(keys[e.key]); }
            if (e.key === 'F9' && selected !== null) { e.preventDefault(); void toggleBreakpoint(cpu, selected); }
            if (e.key === 'f' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); setSearchOpen(true); }
            if (e.key === 'F3') { e.preventDefault(); stepMatch(e.shiftKey ? -1 : 1); }
            const plain = !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey;
            if (plain && e.key.toLowerCase() === 'x' && selected !== null) { e.preventDefault(); findReferences(selected); }
            if (plain && e.key.toLowerCase() === 'n' && selected !== null) { e.preventDefault(); void editLabel(selected); }
            if (plain && e.key.toLowerCase() === 'e' && selected !== null) { e.preventDefault(); setEditAt(selected); }
            const kind = plain ? DATA_KINDS.find(k => k.key && k.key.toLowerCase() === e.key.toLowerCase()) : undefined;
            if (kind && selected !== null) { e.preventDefault(); formatAs(selected, kind.kind); }
            if (plain && ['a', 'c', 'u'].includes(e.key.toLowerCase()) && selected !== null) { e.preventDefault(); formatAs(selected, null); }
            if (e.key === 'Escape' && searchOpen) { closeSearch(); }
            if (e.key === 'Enter' && selected !== null) {
              const line = lines.find(l => l.address === selected);
              if (line?.target !== null && line?.target !== undefined) { e.preventDefault(); go(line.target); }
            }
            if ((e.key === 'Backspace' || (e.altKey && e.key === 'ArrowLeft'))) { e.preventDefault(); back(); }
          }}>
          {shown.map(line => {
            const span = branchSpan;
            const onPath = span !== null && line.address > span.low && line.address < span.high;
            const isTarget = span !== null && line.address === span.target && line.address !== selected;
            const mark = marks.get(line.address);
            const current = line.address === pc;
            const label = labelAt(cpu.code_space, labelKey(line.address));
            const size = fromBase64(line.bytes).length;
            const hasTarget = line.target !== null && line.target !== undefined;
            const name = hasTarget ? targetName(line.target!) : undefined;
            const branch = line.flow === 'INSTRUCTION_FLOW_BRANCH' && hasTarget;
            // What labels say about the row: a function's signature, a label's live value, then the hint.
            const own = entryAt(cpu.code_space, labelKey(line.address));
            const signature = own && typeOf(own.entry) === 'Function' ? signatureOf(own.entry) : '';
            const live = cpu.code_space === LABEL_SPACE ? liveValueAt().get(line.address) : undefined;
            const comment = [signature, live !== undefined ? `= ${live}` : '', line.hint || (name ? `→ ${name}` : '')].filter(Boolean).join('  ');
            const match = hasMatch(line.address, size);
            const isCurrentMatch = searchAt !== null && searchAt >= line.address && searchAt < line.address + size;
            const watch = watchAt(line.address);
            return (
              <div key={line.address}
                className={`cd-row${current ? ' current' : ''}${selected === line.address ? ' selected' : ''}${mark ? ' breakpoint' : ''}${line.in_delay_slot ? ' delay' : ''}${isTarget ? ' branch-target' : ''}${onPath ? ' branch-path' : ''}${match ? ' search-match' : ''}${isCurrentMatch ? ' search-current' : ''}${watch ? ' watched' : ''}`}
                onClick={() => setSelected(line.address)}
                onDoubleClick={() => setEditAt(line.address)}
                onContextMenu={e => showContextMenu(e, [
                  { label: mark ? 'Remove Breakpoint' : 'Set Breakpoint', keybinding: 'F9', run: () => void toggleBreakpoint(cpu, line.address) },
                  { label: 'Run to Here', disabled: !p || !hasCapability('execution.run-to', cpu.id), run: () => void runTo(line.address) },
                  { label: 'Set PC Here', disabled: !canSetPc, run: () => void setPc(line.address) },
                  watch
                    ? { label: 'Remove Watch', run: () => void removeBreakpoint(watch.id) }
                    : { label: 'Add Watch', disabled: !hasCapability('breakpoints.memory', cpu.id), run: () => void addWatchpoint(cpu, cpu.code_space, line.address, size, 'ACCESS') },
                  null,
                  { label: 'Edit…', keybinding: 'E', run: () => setEditAt(line.address) },
                  { label: 'Go to Target Address', keybinding: 'Enter', disabled: !hasTarget, run: () => go(line.target!) },
                  { label: 'Find References', keybinding: 'X', run: () => findReferences(line.address) },
                  { label: label ? 'Rename Label…' : 'Add Label…', keybinding: 'N', run: () => void editLabel(line.address) },
                  { label: 'Add to Label Manager…', run: () => showLabelManager(line.address) },
                  { label: line.data ? `Format as… (now ${line.data})` : 'Format as…', run: () => void pickFormat(line.address) },
                  ...(line.data ? [{ label: 'Show as Code', keybinding: 'A', run: () => formatAs(line.address, null) }] : []),
                  { label: 'Show in Memory', run: () => showMemory(cpu.code_space, line.address) },
                  { label: 'Address History (Snapshots)', run: () => showAddressHistory(cpu.id, line.address) },
                  null,
                  { label: 'Copy Address', run: () => void navigator.clipboard?.writeText(hex(line.address, digits).toUpperCase()) },
                  { label: 'Copy Line', run: () => void navigator.clipboard?.writeText(`${hex(line.address, digits).toUpperCase()}  ${line.text}${comment ? `  ; ${comment}` : ''}`) },
                ])}>
                <span className="cd-gutter" title={mark ? 'Remove breakpoint' : 'Set breakpoint'}
                  onClick={e => { e.stopPropagation(); void toggleBreakpoint(cpu, line.address); }}>
                  {mark && <span className={`disasm-bp${mark.enabled ? '' : ' disabled'}`} />}
                  {current && <span className="cd-pc">▶</span>}
                </span>
                <span className="cd-addr">{hex(line.address, digits).toUpperCase()}</span>
                <span className="cd-word">{wordText(line.bytes, cpu.big_endian)}</span>
                <span className="cd-label" title={label ? [label.name, own?.entry.comment, signature, `${label.source}`].filter(Boolean).join('\n') : undefined}>{label?.name}</span>
                <span className={`cd-op ${line.data ? 'data' : `flow-${line.flow.replace('INSTRUCTION_FLOW_', '').toLowerCase()}`}`}>{line.mnemonic}</span>
                <span className="cd-args">
                  {operandTokens(line.operands).map((t, i) => {
                    const value = t.cls === 'dis-num' ? Number(t.text) : NaN;
                    if (hasTarget && value === line.target) {
                      return <button key={i} className="link-button cd-target" title={name ? `Go to ${name}` : 'Go to target'} onClick={e => { e.stopPropagation(); go(line.target!); }}>{t.text}</button>;
                    }
                    return t.cls ? <span key={i} className={t.cls}>{t.text}</span> : t.text;
                  })}
                  {branch && <span className="cd-distance"> ({branchDistance(line.address, line.target!, size)})</span>}
                </span>
                <span className="cd-comment" title={comment || undefined}>
                  {comment && <>; <Tokens tokens={commentTokens(comment, looksLikeAddress)} nameOf={hintName} /></>}
                </span>
              </div>
            );
          })}
        </div>
        {showRegs && <RegisterPane cpu={cpu} />}
      </div>
      {editAt !== null && <AddressEditor cpu={cpu} address={editAt} onClose={() => { setEditAt(null); if (top !== null) { void load(top); } host.current?.focus(); }} />}
      {showTools && <DebugTools key={cpu.id} cpu={cpu} refs={refs && { ...refs, range: searchRange(d, cpu.code_space, focus ?? refs.target) }} />}
    </div>
  );
}

/** The id of a CPU's program counter register. */
function pcRegister(cpu: Cpu): string {
  return cpu.register_groups.flatMap(g => g.registers).find(r => r.kind === 'REGISTER_KIND_PROGRAM_COUNTER')?.id ?? 'pc';
}

/** Three rows of memory around the line in focus, its bytes picked out. */
function HexStrip({ space, address, length, digits, refresh }: { space: string; address: number; length: number; digits: number; refresh: number }) {
  const start = Math.max(0, Math.floor(address / STRIP) * STRIP - STRIP);
  const [data, setData] = useState<{ start: number; bytes: Uint8Array; unreadable: Array<[number, number]> } | null>(null);
  useEffect(() => {
    let live = true;
    cdp<{ data: string; unreadable: Array<{ offset: number; length: number }> }>('Memory', 'Read', { range: { space, address: start, length: STRIP * STRIP_ROWS }, peek: true })
      .then(reply => { if (live) { setData({ start, bytes: fromBase64(reply.data), unreadable: reply.unreadable.map(u => [u.offset, u.length]) }); } })
      .catch(() => { if (live) { setData(null); } });
    return () => { live = false; };
  }, [space, start, refresh]);
  const unreadable = (i: number) => !!data?.unreadable.some(([o, n]) => i >= o && i < o + n);
  return (
    <div className="cd-hex">
      <div className="cd-hex-row cd-hex-head">
        <span className="cd-hex-addr">{hex(start, digits).toUpperCase()}</span>
        {Array.from({ length: STRIP }, (_, i) => <span key={i} className="cd-hex-byte">+{i.toString(16).toUpperCase()}</span>)}
        <span className="cd-hex-ascii">ASCII</span>
      </div>
      {Array.from({ length: STRIP_ROWS }, (_, row) => {
        const base = start + row * STRIP;
        return (
          <div key={row} className="cd-hex-row">
            <span className="cd-hex-addr">{hex(base, digits).toUpperCase()}</span>
            {Array.from({ length: STRIP }, (_, i) => {
              const at = row * STRIP + i;
              const byte = data && data.start === start && !unreadable(at) ? data.bytes[at] : undefined;
              const on = base + i >= address && base + i < address + length;
              return <span key={i} className={`cd-hex-byte${on ? ' on' : ''}`}>{byte === undefined ? '??' : hex(byte, 2).toUpperCase()}</span>;
            })}
            <span className="cd-hex-ascii">
              {Array.from({ length: STRIP }, (_, i) => {
                const at = row * STRIP + i;
                const byte = data && data.start === start && !unreadable(at) ? data.bytes[at] : undefined;
                const on = base + i >= address && base + i < address + length;
                return <span key={i} className={on ? 'on' : undefined}>{byte === undefined ? '.' : asciiOf(byte)}</span>;
              })}
            </span>
          </div>
        );
      })}
    </div>
  );
}

/** Call stack, threads, breakpoints, watches and modules under the listing, as Code Designer's bottom panel. */
function DebugTools({ cpu, refs }: { cpu: Cpu; refs: { target: number; serial: number; range?: { start: number; length: number; name: string } } | null }) {
  const [tab, setTab] = useState<string>(() => stored('tab', 'breakpoints'));
  // Asking for references shows them.
  useEffect(() => { if (refs) { setTab('refs'); } }, [refs?.serial]);
  // The thread whose calls Call Stack shows (picked in Threads); none for the CPU as it is now.
  const [thread, setThread] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  const tabs = [
    ...(hasCapability('call-stack', cpu.id) ? [{ id: 'callstack', name: 'Call Stack', count: 0 }] : []),
    ...(hasCapability('threads', cpu.id) ? [{ id: 'threads', name: 'Threads', count: 0 }] : []),
    { id: 'breakpoints', name: 'Breakpoints', count: breakpoints().filter(b => b.kind === 'BREAKPOINT_KIND_EXECUTE').length },
    ...(hasCapability('breakpoints.memory', cpu.id) ? [{ id: 'watches', name: 'Watches', count: breakpoints().filter(b => b.kind !== 'BREAKPOINT_KIND_EXECUTE').length }] : []),
    ...(hasCapability('modules') ? [{ id: 'modules', name: 'Modules', count: 0 }] : []),
    ...(refs ? [{ id: 'refs', name: 'References', count: 0 }] : []),
  ];
  const current = tabs.find(t => t.id === tab) ?? tabs.find(t => t.id === 'breakpoints')!;
  const live = current.id === 'callstack' || current.id === 'threads';
  return (
    <div className="cd-tools">
      <div className="cd-tabs">
        {tabs.map(t => (
          <button key={t.id} className={`cd-tab${t.id === current.id ? ' active' : ''}`} onClick={() => { setTab(t.id); store('tab', t.id); }}>
            {t.name}{t.count ? <span className="cd-tab-count">{t.count}</span> : null}
          </button>
        ))}
        <span className="spacer" />
        {live && <button className="action" title="Refresh" onClick={() => setRefresh(r => r + 1)}><Codicon name="refresh" /></button>}
      </div>
      <div className="cd-tools-body">
        {current.id === 'callstack' ? <CallStackTable cpu={cpu} thread={thread} onClear={() => setThread(null)} refresh={refresh} />
          : current.id === 'threads' ? <ThreadsTable cpu={cpu} selected={thread} onSelect={setThread} refresh={refresh} />
            : current.id === 'refs' && refs ? (refs.range
              ? <ReferencesTable cpu={cpu} target={refs.target} range={refs.range} />
              : <div className="run-empty"><p>Nothing here can be searched for references: go to code or RAM first.</p></div>)
            : current.id === 'watches' ? <WatchesTable />
              : current.id === 'modules' ? <ModulesTable /> : <BreakpointsView only="execute" />}
      </div>
    </div>
  );
}

export function renderDisassembly() {
  return <Disassembly />;
}
