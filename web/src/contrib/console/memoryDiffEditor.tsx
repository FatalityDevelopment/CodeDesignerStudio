// The Memory Diff editor, as Code Designer's: pick two sides (a snapshot the emulator keeps, memory now, or a dump
// file), Compare, and read what changed as hunks of changed words: each side's value, the difference, and what the
// words disassemble to. A hunk opens in Memory, and its words copy as cheat codes (the console's raw format).

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { writeCodes } from '../../platform/cheats';
import { showFileDialog } from '../../platform/fileDialog';
import { fs } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { cdp, description, hasCapability, status } from './consoleService';
import { fromBase64, hex, toBase64, type Instruction, type MemorySpace } from './cdp';
import {
  changedBytes, diffBuffers, fromWire, hunkWords, toHunks, wordValue, type DiffSide, type DiffWord, type Hunk, type WireChange,
} from './memoryDiff';
import { showMemory } from './memoryEditor';

export const MEMORY_DIFF = 'console.memoryDiff';
/** Hunks drawn at first; Show More adds as many again. */
const PAGE = 200;
/** Changes asked of the emulator, at most. */
const LIMIT = 100_000;

interface Snapshot { id: string; name: string; frame: number; bytes: number; taken_ms: number }

interface Result {
  a: string;
  b: string;
  hunks: Hunk[];
  /** Changes the emulator counted past what it sent, or the local compare stopped at. */
  truncated: boolean;
  at: Date;
}

const sideA = signal<DiffSide | null>(null);
const sideB = signal<DiffSide>({ kind: 'now' });
const spaceId = signal<string>('');
const result = signal<Result | null>(null);
const snapshots = signal<Snapshot[]>([]);

export function showMemoryDiff(): void {
  editors.openEditor({ typeId: MEMORY_DIFF, resource: 'console-memory-diff', title: 'Memory Diff', icon: 'diff' });
}

/** Opens Memory Diff comparing `a` with `b` (of `space`), as the Snapshot Manager's Compare does. */
export async function compareInMemoryDiff(a: DiffSide, b: DiffSide, space: string): Promise<void> {
  sideA.set(a);
  sideB.set(b);
  spaceId.set(space);
  showMemoryDiff();
  result.set(await compare(a, b, space));
}

async function refreshSnapshots(): Promise<void> {
  try { snapshots.set((await cdp<{ snapshots?: Snapshot[] }>('Snapshots', 'List')).snapshots ?? []); }
  catch { snapshots.set([]); }
}

const sideLabel = (s: DiffSide) => (s.kind === 'now' ? 'Memory now' : s.kind === 'snapshot' ? s.name : s.path.split(/[\\/]/).pop() ?? s.path);

/** The spaces a snapshot or dump can be of: memory, not I/O, at most 64 MiB. */
function diffableSpaces(): MemorySpace[] {
  return (description()?.spaces ?? []).filter(s => s.size > 0 && s.size <= 64 * 1024 * 1024 && !/io|register/i.test(s.kind));
}

async function readSide(side: DiffSide, space: string, length: number): Promise<Uint8Array> {
  if (side.kind === 'file') { return (await fs.read(side.path)).bytes; }
  if (side.kind === 'now') {
    return fromBase64((await cdp<{ data: string }>('Memory', 'Read', { range: { space, address: 0, length }, peek: true })).data);
  }
  throw new Error('A snapshot can be compared with another snapshot or with memory now, not with a dump file.');
}

async function compare(a: DiffSide, b: DiffSide, space: string): Promise<Result> {
  if (a.kind === 'snapshot' && (b.kind === 'snapshot' || b.kind === 'now')) {
    const reply = await cdp<{ changes?: WireChange[]; total?: number | string }>('Snapshots', 'Diff', { from: a.id, to: b.kind === 'snapshot' ? b.id : '', limit: LIMIT });
    const changes = (reply.changes ?? []).map(fromWire);
    return { a: sideLabel(a), b: sideLabel(b), hunks: toHunks(changes), truncated: Number(reply.total ?? 0) > changes.length, at: new Date() };
  }
  if (a.kind === 'now' && b.kind === 'snapshot') { throw new Error('Put the snapshot on side A to compare it with memory now.'); }
  if (a.kind === 'now' && b.kind === 'now') { throw new Error('Pick a snapshot or a dump for side A.'); }
  const size = diffableSpaces().find(s => s.id === space)?.size;
  const fileLength = a.kind === 'file' ? (await fs.stat(a.path)).size : b.kind === 'file' ? (await fs.stat(b.path)).size : 0;
  const length = Math.min(size ?? fileLength, fileLength || size || 0);
  const [bytesA, bytesB] = await Promise.all([readSide(a, space, length), readSide(b, space, length)]);
  const { changes, truncated } = diffBuffers(bytesA, bytesB, space, 0, 4, LIMIT);
  return { a: sideLabel(a), b: sideLabel(b), hunks: toHunks(changes), truncated, at: new Date() };
}

function bytesHex(bytes: Array<number | undefined>, changed: boolean[], cls: string) {
  // Little-endian bytes shown most significant first, as a word reads.
  return [...bytes.keys()].reverse().map(i => (
    <span key={i} className={changed[i] ? cls : undefined}>{bytes[i] === undefined ? '··' : bytes[i]!.toString(16).toUpperCase().padStart(2, '0')}</span>
  ));
}

function delta(w: DiffWord): string {
  const a = wordValue(w.before);
  const b = wordValue(w.after);
  if (a === undefined || b === undefined) { return ''; }
  const sa = a | 0;
  const sb = b | 0;
  const d = sb - sa;
  const fa = new Float32Array(new Uint32Array([a]).buffer)[0];
  const fb = new Float32Array(new Uint32Array([b]).buffer)[0];
  const floats = Number.isFinite(fa) && Number.isFinite(fb) && Math.abs(fa) > 1e-6 && Math.abs(fa) < 1e9 && Math.abs(fb) > 1e-6 && Math.abs(fb) < 1e9;
  return `${d > 0 ? '+' : ''}${d}${floats ? ` · ${fa.toPrecision(5)} → ${fb.toPrecision(5)}` : ''}`;
}

/**
 * Disassembles a hunk's words on both sides once it scrolls into view: one request per side, the hunk's bytes laid
 * out from its first word (bytes a side does not know are zero; only changed words, which it knows, are shown).
 */
function useDisassembly(h: Hunk, words: DiffWord[], on: boolean, visible: boolean) {
  const [asm, setAsm] = useState<{ a: Map<number, string>; b: Map<number, string> } | null>(null);
  useEffect(() => {
    if (!on || !visible || asm || status().state !== 'connected' || !words.length) { return; }
    const space = description()?.spaces.find(s => s.id === h.space);
    const cpu = description()?.cpus.find(c => space?.cpus.includes(c.id)) ?? description()?.cpus[0];
    if (!cpu) { return; }
    let live = true;
    const base = words[0].address;
    const length = words[words.length - 1].address + 4 - base;
    const side = async (pick: (w: DiffWord) => Array<number | undefined>) => {
      const data = new Uint8Array(length);
      for (const w of words) { pick(w).forEach((b, i) => { data[w.address - base + i] = b ?? 0; }); }
      const map = new Map<number, string>();
      try {
        const reply = await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', {
          cpu: cpu.id, address: { space: h.space, address: base }, data: toBase64(data),
        });
        for (const i of reply.instructions) { map.set(Number(i.address), i.text); }
      } catch { /* no disassembler for this space */ }
      return map;
    };
    void Promise.all([side(w => w.before), side(w => w.after)]).then(([a, b]) => { if (live) { setAsm({ a, b }); } });
    return () => { live = false; };
  }, [h, on, visible]);
  return on ? asm : null;
}

/** Whether the element has come into view (once true, stays true). */
function useSeen(): [(el: HTMLElement | null) => void, boolean] {
  const [seen, setSeen] = useState(false);
  const [el, setEl] = useState<HTMLElement | null>(null);
  useEffect(() => {
    if (!el || seen) { return; }
    const o = new IntersectionObserver(entries => { if (entries.some(e => e.isIntersecting)) { setSeen(true); } });
    o.observe(el);
    return () => o.disconnect();
  }, [el, seen]);
  return [setEl, seen];
}

function HunkView({ h, disasm, consoleId }: { h: Hunk; disasm: boolean; consoleId?: string }) {
  const words = useMemo(() => hunkWords(h), [h]);
  const [ref, seen] = useSeen();
  const asm = useDisassembly(h, words, disasm, seen);
  const copyCodes = () => {
    if (!consoleId) { return; }
    const lines: string[] = [];
    for (const w of words) {
      const bytes = w.after;
      if (bytes.some(b => b === undefined)) { continue; }
      const codes = writeCodes(consoleId, h.space, w.address, new Uint8Array(bytes as number[]));
      if (!codes) { info(`Codes cannot write ${h.space} on this console.`); return; }
      lines.push(...codes);
    }
    void navigator.clipboard.writeText(lines.join('\n')).then(
      () => info(`Copied ${lines.length} code${lines.length === 1 ? '' : 's'} (side B's values).`),
      err => showError(`Copy as Codes: ${(err as Error).message}`),
    );
  };
  return (
    <div className="mdiff-hunk" ref={ref}>
      <div className="mdiff-hunk-head">
        <span className="mdiff-at">@@ {h.space} {hex(h.start)}–{hex(h.end - 1)}</span>
        <span className="muted">{h.bytes} byte{h.bytes === 1 ? '' : 's'} in {words.length} word{words.length === 1 ? '' : 's'}</span>
        <span className="spacer" />
        {consoleId && <button className="link-button" onClick={copyCodes} title="Copy side B's words as raw cheat codes">Copy as Codes</button>}
        <button className="link-button" onClick={() => showMemory(h.space, h.start)}>Memory</button>
      </div>
      <table className="mdiff-words">
        <tbody>
          {words.map(w => (
            <tr key={w.address}>
              <td className="mdiff-addr">{hex(w.address)}</td>
              <td className="mdiff-a"><code>{bytesHex(w.before, w.changed, 'mdiff-del')}</code></td>
              <td className="mdiff-b"><code>{bytesHex(w.after, w.changed, 'mdiff-add')}</code></td>
              <td className="muted mdiff-delta">{delta(w)}</td>
              {disasm && <td className="mdiff-asm"><code className="mdiff-asm-a">{asm?.a.get(w.address) ?? ''}</code></td>}
              {disasm && <td className="mdiff-asm"><code className="mdiff-asm-b">{asm?.b.get(w.address) ?? ''}</code></td>}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function SidePicker({ label, value, allowNow, onChange }: { label: string; value: DiffSide | null; allowNow: boolean; onChange: (s: DiffSide) => void }) {
  const key = value ? (value.kind === 'snapshot' ? `snapshot:${value.id}` : value.kind === 'file' ? 'file' : 'now') : '';
  return (
    <label className="mdiff-side">
      <span className="mdiff-side-label">{label}</span>
      <select className="select" value={key} onChange={async e => {
        const v = e.target.value;
        if (v === 'now') { onChange({ kind: 'now' }); return; }
        if (v === 'browse') {
          const path = await showFileDialog({ title: `Dump file for side ${label}`, key: 'console.memoryDump', filters: [{ label: 'Memory dumps', extensions: ['bin', 'raw', 'dump'] }] });
          if (path) { onChange({ kind: 'file', path }); }
          return;
        }
        const snap = snapshots().find(s => `snapshot:${s.id}` === v);
        if (snap) { onChange({ kind: 'snapshot', id: snap.id, name: snap.name || `Snapshot ${snap.id}` }); }
      }}>
        {!value && <option value="">Choose…</option>}
        {allowNow && <option value="now">Memory now</option>}
        {snapshots().map(s => <option key={s.id} value={`snapshot:${s.id}`}>{s.name || `Snapshot ${s.id}`}{s.frame ? ` (frame ${s.frame})` : ''}</option>)}
        {value?.kind === 'file' && <option value="file">{sideLabel(value)}</option>}
        <option value="browse">Dump file…</option>
      </select>
    </label>
  );
}

function MemoryDiff() {
  const connected = status().state === 'connected';
  const d = description();
  const [busy, setBusy] = useState('');
  const [shown, setShown] = useState(PAGE);
  const [disasm, setDisasm] = useState(false);
  const [filter, setFilter] = useState('');
  const r = result();
  const spaces = diffableSpaces();
  const space = spaces.find(s => s.id === spaceId()) ?? spaces.find(s => s.id === 'ee-ram') ?? spaces[0];

  useEffect(() => { if (connected) { void refreshSnapshots(); } }, [connected]);

  const run = async (what: string, work: () => Promise<void>) => {
    setBusy(what);
    try { await work(); } catch (err) { showError(`${what}: ${(err as Error).message}`); } finally { setBusy(''); }
  };

  const take = () => run('Take Snapshot', async () => {
    if (!space) { throw new Error('The emulator has no memory to snapshot.'); }
    const name = await showInputBox({ title: `Name the snapshot of ${space.name}`, value: `${space.name} ${new Date().toLocaleTimeString()}` });
    if (name === undefined) { return; }
    const snap = await cdp<Snapshot>('Snapshots', 'Take', { name, ranges: [{ space: space.id, address: 0, length: space.size }] });
    await refreshSnapshots();
    const side: DiffSide = { kind: 'snapshot', id: snap.id, name: snap.name || name };
    // The first snapshot becomes A; later ones B, so Take, play, Take, Compare works.
    if (!sideA() || sideA()!.kind !== 'snapshot') { sideA.set(side); } else { sideB.set(side); }
  });

  const drop = () => run('Drop Snapshots', async () => {
    for (const s of snapshots()) { await cdp('Snapshots', 'Drop', { id: s.id }).catch(() => {}); }
    if (sideA()?.kind === 'snapshot') { sideA.set(null); }
    if (sideB().kind === 'snapshot') { sideB.set({ kind: 'now' }); }
    await refreshSnapshots();
  });

  const doCompare = () => run('Compare', async () => {
    const a = sideA();
    if (!a) { throw new Error('Choose side A.'); }
    result.set(await compare(a, sideB(), space?.id ?? 'ee-ram'));
    setShown(PAGE);
  });

  const range = useMemo(() => {
    const m = /^\s*(?:0x)?([0-9a-f]+)\s*(?:-|\.\.|–)\s*(?:0x)?([0-9a-f]+)\s*$/i.exec(filter);
    return m ? { from: parseInt(m[1], 16), to: parseInt(m[2], 16) } : null;
  }, [filter]);
  const hunks = (r?.hunks ?? []).filter(h => !range || (h.end > range.from && h.start <= range.to));
  const consoleId = d?.system.id;
  const canCopy = !!consoleId && hunks.some(h => writeCodes(consoleId, h.space, h.start - (h.start % 4), new Uint8Array(4)));

  if (!connected && !r && sideA()?.kind !== 'file') {
    return <div className="editor-message">No emulator is connected. Start one from Run and Debug to compare snapshots or memory, or choose two dump files.<p><SidePicker label="A" value={sideA()} allowNow={false} onChange={s => sideA.set(s)} /></p></div>;
  }

  return (
    <div className="mdiff">
      <div className="mdiff-toolbar">
        <SidePicker label="A" value={sideA()} allowNow={false} onChange={s => sideA.set(s)} />
        <Codicon name="arrow-right" />
        <SidePicker label="B" value={sideB()} allowNow onChange={s => sideB.set(s)} />
        {spaces.length > 1 && (
          <label className="mdiff-side" title="The memory snapshots are taken of, and that dump files hold">
            <span className="mdiff-side-label">of</span>
            <select className="select" value={space?.id} onChange={e => spaceId.set(e.target.value)}>
              {spaces.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}
            </select>
          </label>
        )}
        <button className="button" disabled={!!busy || !sideA()} onClick={() => void doCompare()}><Codicon name="diff" /> Compare</button>
        <span className="spacer" />
        {connected && hasCapability('snapshots') && (
          <>
            <button className="button secondary" disabled={!!busy} onClick={() => void take()}><Codicon name="device-camera" /> Take Snapshot</button>
            <button className="action" title="Drop every snapshot" disabled={!!busy || !snapshots().length} onClick={() => void drop()}><Codicon name="trash" /></button>
          </>
        )}
      </div>
      {busy && <div className="mdiff-status muted"><Codicon name="loading" className="codicon-modifier-spin" /> {busy}…</div>}
      {!r && !busy && (
        <div className="mdiff-empty muted">
          Take a snapshot, let the game change something, then Compare it with memory now (or take another). Snapshots
          stay in the emulator; dump files are read from disk.
        </div>
      )}
      {r && (
        <>
          <div className="mdiff-summary">
            <span><b>{r.a}</b> → <b>{r.b}</b></span>
            <span className="muted">
              {r.hunks.length.toLocaleString()} hunk{r.hunks.length === 1 ? '' : 's'} · {changedBytes(r.hunks).toLocaleString()} bytes changed
              {r.truncated ? ' · more changes than shown' : ''} · {r.at.toLocaleTimeString()}
            </span>
            <span className="spacer" />
            <input className="input mdiff-filter" placeholder="Address range: 100000-1FFFFF" value={filter} onChange={e => { setFilter(e.target.value); setShown(PAGE); }} />
            <label className="mdiff-check"><input type="checkbox" checked={disasm} disabled={!connected} onChange={e => setDisasm(e.target.checked)} /> Disassembly</label>
          </div>
          <div className="mdiff-hunks">
            {hunks.length === 0 && <div className="muted mdiff-empty">{r.hunks.length ? 'No changes in this range.' : 'Nothing changed.'}</div>}
            {hunks.slice(0, shown).map(h => <HunkView key={`${h.space}:${h.start}`} h={h} disasm={disasm} consoleId={canCopy ? consoleId : undefined} />)}
            {hunks.length > shown && (
              <button className="button secondary mdiff-more" onClick={() => setShown(shown + PAGE)}>
                Show {Math.min(PAGE, hunks.length - shown).toLocaleString()} more of {(hunks.length - shown).toLocaleString()}
              </button>
            )}
          </div>
        </>
      )}
    </div>
  );
}

export function renderMemoryDiff() {
  return <MemoryDiff />;
}
