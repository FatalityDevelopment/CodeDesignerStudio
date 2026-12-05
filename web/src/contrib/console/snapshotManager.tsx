// The Snapshot Manager, as Code Designer's: the running game's snapshots saved on disk (snapshotStore.ts), each
// with its screenshot, when it was taken, its notes and the memory it holds. Take one, name it and say what was
// happening; later put it back into the emulator, compare it (with memory now or another snapshot) in Memory Diff,
// open its memory as a dump in Disassembly and Memory, or delete it. Address History reads one address in every
// snapshot, oldest first, with what each value disassembles to and where it changed.

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { signal } from '../../base/signals';
import { confirm } from '../../platform/dialogs';
import { fs, joinPath } from '../../platform/fileSystem';
import { gameBySerial, normalizeSerial } from '../../platform/gameInfo';
import { error as showError, info } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { bytesText, disassemble } from './addressEditor';
import { fromBase64, hex, type Cpu } from './cdp';
import { cdp, description, paused, status } from './consoleService';
import { showDisassembly } from './disassemblyEditor';
import { GameCover } from './gameCover';
import { compareInMemoryDiff } from './memoryDiffEditor';
import { openMemoryDump } from './memoryDump';
import {
  addressHistory, defaultSnapshotSpaces, deleteSnapshot, listSnapshots, restoreSnapshot, restoresMachine, snapshotSpaces, takeSnapshot, updateSnapshot,
  type HistoryEntry, type SavedSnapshot,
} from './snapshotStore';

export const SNAPSHOT_MANAGER = 'console.snapshotManager';

type Tab = 'snapshots' | 'history';
const tab = signal<Tab>('snapshots');
/** An address History was asked to show (from Disassembly), with its CPU. */
const historyRequest = signal<{ cpu: string; address: number; serial: number } | null>(null);
let requests = 0;

export function showSnapshotManager(): void {
  editors.openEditor({ typeId: SNAPSHOT_MANAGER, resource: 'console-snapshots', title: 'Snapshots', icon: 'device-camera' });
}

/** Opens Address History at an address (as a CPU sees it). */
export function showAddressHistory(cpu: string, address: number): void {
  historyRequest.set({ cpu, address, serial: ++requests });
  tab.set('history');
  showSnapshotManager();
}

function size(n: number): string {
  return n >= 1 << 20 ? `${+(n / (1 << 20)).toFixed(1)} MiB` : `${Math.ceil(n / 1024)} KiB`;
}

function when(ms: number): string {
  return ms ? new Date(ms).toLocaleString() : '';
}

function SnapshotCard({ s, selected, onSelect }: { s: SavedSnapshot; selected: boolean; onSelect: () => void }) {
  return (
    <button className={`snap-card${selected ? ' selected' : ''}`} onClick={onSelect} aria-pressed={selected}>
      <div className="snap-shot">
        {s.screenshot ? <img src={fs.url(joinPath(s.dir, s.screenshot))} alt="" loading="lazy" /> : <Codicon name="device-camera" />}
      </div>
      <div className="snap-card-text">
        <div className="snap-name">{s.name}</div>
        <div className="muted snap-meta">{when(s.taken)}{s.frame !== undefined ? ` · frame ${s.frame}` : ''}</div>
        {s.notes && <div className="muted snap-notes">{s.notes}</div>}
      </div>
    </button>
  );
}

function SnapshotDetail({ s, all, busy, run, onChanged }: {
  s: SavedSnapshot; all: SavedSnapshot[]; busy: boolean; run: (what: string, work: (progress: (t: string) => void) => Promise<void>) => void;
  onChanged: (next: SavedSnapshot | null) => void;
}) {
  const [notes, setNotes] = useState(s.notes ?? '');
  const [other, setOther] = useState('');
  useEffect(() => { setNotes(s.notes ?? ''); setOther(''); }, [s.dir]);
  const connected = status().state === 'connected';
  const total = s.regions.reduce((n, r) => n + r.length, 0);
  const firstSpace = s.regions.find(r => r.space === 'ee-ram') ?? s.regions[0];

  const rename = async () => {
    const name = await showInputBox({ title: 'Rename the snapshot', value: s.name });
    if (name?.trim()) { onChanged(await updateSnapshot(s, { name: name.trim() })); }
  };
  const restore = () => run('Restoring', async progress => {
    const detail = restoresMachine(s)
      ? 'The whole machine goes back to that moment: memory, CPUs and graphics.'
      : 'Only its memory is written over the game\'s; the CPUs and graphics go on from now, so the game may hang. Snapshots taken from now on keep the whole machine.';
    if (!(await confirm(`Put "${s.name}" back into the emulator?`, detail, 'Restore'))) { return; }
    const written = await restoreSnapshot(s, progress);
    info(`Restored ${size(written)} from "${s.name}".`);
  });
  const compareNow = () => run('Comparing', async () => {
    if (!firstSpace) { return; }
    await compareInMemoryDiff({ kind: 'file', path: joinPath(s.dir, firstSpace.file) }, { kind: 'now' }, firstSpace.space);
  });
  const compareOther = (dir: string) => run('Comparing', async () => {
    const b = all.find(x => x.dir === dir);
    const region = b?.regions.find(r => r.space === firstSpace?.space);
    if (!b || !region || !firstSpace) { throw new Error('The other snapshot holds none of this memory.'); }
    await compareInMemoryDiff({ kind: 'file', path: joinPath(s.dir, firstSpace.file) }, { kind: 'file', path: joinPath(b.dir, region.file) }, firstSpace.space);
  });
  const openDump = (region: SavedSnapshot['regions'][number]) => run('Opening', async () => {
    // The dump disassembles as the CPU that runs that memory (EE RAM as the EE, IOP RAM as the IOP).
    const like = /iop/i.test(region.space) ? 'iop' : 'ee';
    await openMemoryDump(joinPath(s.dir, region.file), region.address, like);
  });
  const remove = async () => {
    if (!(await confirm(`Delete the snapshot "${s.name}"?`, 'Its folder and memory dumps are removed from disk.', 'Delete'))) { return; }
    try { await deleteSnapshot(s); onChanged(null); } catch (err) { showError(`Deleting: ${(err as Error).message}`); }
  };

  return (
    <div className="snap-detail">
      <div className="snap-detail-shot">
        {s.screenshot ? <img src={fs.url(joinPath(s.dir, s.screenshot))} alt="" /> : <div className="muted snap-noshot">No screenshot</div>}
      </div>
      <div className="snap-detail-head">
        <h2>{s.name}</h2>
        <button className="action" title="Rename" onClick={() => void rename()}><Codicon name="edit" /></button>
      </div>
      <div className="cd-badges">
        <span className="cd-badge">{when(s.taken)}</span>
        {s.frame !== undefined && <span className="cd-badge">frame {s.frame}</span>}
        <span className="cd-badge">{size(total)}</span>
        {s.state && <span className="cd-badge" title="It keeps the emulator's save state too: restoring puts the whole machine back">whole machine</span>}
        {s.emulator && <span className="cd-badge">{s.emulator}</span>}
      </div>
      <textarea className="input snap-notes-edit" placeholder="Notes: what was happening, what to look for…" value={notes}
        onChange={e => setNotes(e.target.value)} onBlur={() => { if (notes !== (s.notes ?? '')) { void updateSnapshot(s, { notes: notes.trim() }).then(onChanged); } }} />
      <div className="account-buttons">
        <button className="button" disabled={busy || !connected} title={!connected ? 'Start the game first' : restoresMachine(s) ? 'Put the whole machine back to that moment' : 'Write its memory back into the emulator (memory only)'} onClick={restore}><Codicon name="debug-restart" /> Restore</button>
        <button className="button secondary" disabled={busy || !connected || !firstSpace} title="What changed between it and memory now" onClick={compareNow}><Codicon name="diff" /> Compare with Now</button>
        <select className="select" value={other} disabled={busy || all.length < 2} onChange={e => { setOther(e.target.value); if (e.target.value) { compareOther(e.target.value); } }}
          title="Compare with another snapshot">
          <option value="">Compare with…</option>
          {all.filter(x => x.dir !== s.dir).map(x => <option key={x.dir} value={x.dir}>{x.name} · {when(x.taken)}</option>)}
        </select>
        <button className="button secondary" onClick={() => void remove()}><Codicon name="trash" /> Delete</button>
      </div>
      <div className="compat-title">Memory</div>
      <table className="cd-table snap-regions">
        <tbody>
          {s.regions.map(r => (
            <tr key={r.file}>
              <td>{description()?.spaces.find(sp => sp.id === r.space)?.name ?? r.space}</td>
              <td className="num">{size(r.length)}</td>
              <td><button className="link-button" onClick={() => openDump(r)}>Open in Disassembly</button></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** One address in every snapshot, oldest first, with what changed, and the value now. */
function AddressHistory({ snapshots }: { snapshots: SavedSnapshot[] }) {
  const d = description();
  const cpus = d?.cpus ?? [];
  const request = historyRequest();
  const [cpuId, setCpuId] = useState(request?.cpu ?? cpus[0]?.id ?? '');
  const [text, setText] = useState(request ? hex(request.address, 8).toUpperCase() : '');
  const [rows, setRows] = useState<Array<HistoryEntry & { asm: string }> | null>(null);
  const [now, setNow] = useState<Uint8Array | null>(null);
  const [problem, setProblem] = useState('');
  const cpu: Cpu | undefined = cpus.find(c => c.id === cpuId) ?? cpus[0];
  const address = /^\s*(?:0x)?[0-9a-f]{1,8}\s*$/i.test(text) ? parseInt(text.trim().replace(/^0x/i, ''), 16) >>> 0 : null;

  useEffect(() => {
    if (!request) { return; }
    setCpuId(request.cpu);
    setText(hex(request.address, 8).toUpperCase());
  }, [request?.serial]);

  const look = async () => {
    if (address === null || !cpu) { setProblem('Type an address in hex.'); return; }
    setProblem('');
    try {
      const found = await addressHistory(snapshots, cpu.code_space, address, 4);
      const withAsm = await Promise.all(found.map(async e => {
        const line = status().state === 'connected' ? await disassemble(cpu, address, e.data).catch(() => undefined) : undefined;
        return { ...e, asm: line ? `${line.mnemonic} ${line.operands}`.trim() : '' };
      }));
      setRows(withAsm);
      if (status().state === 'connected') {
        const r = await cdp<{ data: string }>('Memory', 'Read', { range: { space: cpu.code_space, address, length: 4 }, peek: true }).catch(() => null);
        setNow(r ? fromBase64(r.data) : null);
      } else { setNow(null); }
    } catch (err) { setProblem((err as Error).message); }
  };
  useEffect(() => { if (address !== null && cpu) { void look(); } }, [request?.serial, snapshots]);

  const big = cpu?.big_endian ?? false;
  const nowText = now ? bytesText(now, big) : '';
  return (
    <div className="snap-history">
      <div className="snap-history-bar">
        {cpus.length > 1 && (
          <select className="select" value={cpu?.id} onChange={e => setCpuId(e.target.value)} aria-label="CPU">
            {cpus.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        )}
        <input className="input snap-address" placeholder="Address (hex), as the CPU sees it: 00347A50" value={text} spellCheck={false}
          onChange={e => setText(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') { void look(); } }} />
        <button className="button" disabled={address === null} onClick={() => void look()}><Codicon name="history" /> Look Up</button>
        <span className="muted">The word there in each snapshot, oldest first; changes are marked.</span>
      </div>
      {problem && <div className="ae-problem">{problem}</div>}
      {!cpu && <div className="muted">Start the emulator once so Studio knows its CPUs.</div>}
      {rows && !rows.length && <div className="muted ae-empty">No snapshot holds this address.</div>}
      {rows && rows.length > 0 && (
        <table className="cd-table snap-history-table">
          <thead><tr><th>Value</th><th>Disassembly</th><th>Snapshot</th><th>Taken</th><th className="num">Frame</th></tr></thead>
          <tbody>
            {rows.map((r, i) => {
              const value = bytesText(r.data, big);
              const changed = i > 0 && value !== bytesText(rows[i - 1].data, big);
              return (
                <tr key={r.snapshot.dir} className={changed ? 'ae-changed' : ''} title={changed ? 'Changed since the snapshot before' : ''}>
                  <td className="cd-table-address">{changed && <Codicon name="arrow-small-right" />}{value}</td>
                  <td>{r.asm}</td>
                  <td className="cd-table-name">{r.snapshot.name}</td>
                  <td className="muted">{when(r.snapshot.taken)}</td>
                  <td className="num">{r.snapshot.frame ?? ''}</td>
                </tr>
              );
            })}
            {now && (
              <tr className={`ae-now${nowText !== bytesText(rows[rows.length - 1].data, big) ? ' ae-changed' : ''}`}>
                <td className="cd-table-address">{nowText}</td><td colSpan={4} className="muted">now, in the emulator</td>
              </tr>
            )}
          </tbody>
        </table>
      )}
      {address !== null && cpu && (
        <div className="account-buttons">
          <button className="link-button" onClick={() => showDisassembly(cpu.id, address)}>Show in Disassembly</button>
        </div>
      )}
    </div>
  );
}

function SnapshotManager() {
  const d = description();
  const connected = status().state === 'connected';
  const serial = d?.game?.serial ? normalizeSerial(d.game.serial) : undefined;
  const [snapshots, setSnapshots] = useState<SavedSnapshot[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState('');
  const [spaces, setSpaces] = useState<string[]>(() => loadJson<{ spaces: string[] }>('snapshots.spaces', { spaces: [] }).spaces);
  const available = connected ? snapshotSpaces() : [];
  const chosen = spaces.filter(id => available.some(s => s.id === id));
  const effective = chosen.length ? chosen : defaultSnapshotSpaces();
  const known = gameBySerial(d?.system.id ?? 'ps2', serial);

  const load = async () => {
    try { setSnapshots(await listSnapshots(serial)); } catch (err) { showError((err as Error).message); setSnapshots([]); }
  };
  useEffect(() => { void load(); }, [serial]);

  const run = (what: string, work: (progress: (t: string) => void) => Promise<void>) => {
    setBusy(`${what}…`);
    void work(t => setBusy(`${what}: ${t}`))
      .catch(err => showError(`${what}: ${(err as Error).message}`))
      .finally(() => setBusy(''));
  };

  const take = () => run('Taking a snapshot', async progress => {
    const name = await showInputBox({ title: 'Name the snapshot', placeholder: 'What is happening in the game', value: `Snapshot ${(snapshots?.length ?? 0) + 1}` });
    if (name === undefined) { return; }
    const s = await takeSnapshot(name.trim() || 'Snapshot', effective, progress);
    await load();
    setSelected(s.dir);
    info(`Saved the snapshot "${s.name}".`);
  });

  const toggleSpace = (id: string) => {
    const base = chosen.length ? chosen : defaultSnapshotSpaces();
    const next = base.includes(id) ? base.filter(x => x !== id) : [...base, id];
    setSpaces(next);
    saveJson('snapshots.spaces', { spaces: next });
  };

  const list = snapshots ?? [];
  const current = list.find(s => s.dir === selected) ?? list[0];
  const totalSize = useMemo(() => list.reduce((n, s) => n + s.regions.reduce((m, r) => m + r.length, 0), 0), [list]);
  const t = tab();
  return (
    <div className="snaps">
      <div className="snaps-header">
        {d && serial && <GameCover console={d.system.id} serial={serial} title={known?.title ?? d.game?.title} file={d.game?.path} className="small" />}
        <div>
          <h1>Snapshots</h1>
          <div className="muted">{serial ? `${known?.title ?? d?.game?.title ?? serial} · ${serial}` : connected ? 'No game loaded' : 'No emulator connected: snapshots without a game'}
            {snapshots ? ` · ${list.length} snapshot${list.length === 1 ? '' : 's'}, ${size(totalSize)}` : ''}</div>
        </div>
        <span className="spacer" />
        <div className="custom-tabs" role="tablist">
          <button role="tab" aria-selected={t === 'snapshots'} className={`custom-tab${t === 'snapshots' ? ' active' : ''}`} onClick={() => tab.set('snapshots')}><Codicon name="device-camera" /> Snapshots</button>
          <button role="tab" aria-selected={t === 'history'} className={`custom-tab${t === 'history' ? ' active' : ''}`} onClick={() => tab.set('history')}><Codicon name="history" /> Address History</button>
        </div>
      </div>
      <div className="cd-toolbar">
        <button className="cd-tool active" disabled={!connected || !!busy} title={connected ? 'Save the chosen memory and the screen' : 'Start the game first'} onClick={take}>
          <Codicon name="device-camera" /><span>Take Snapshot</span>
        </button>
        {available.length > 0 && <span className="muted">of</span>}
        {available.map(s => (
          <label key={s.id} className="ctl-check" title={`${s.name} (${size(s.size)})`}>
            <input type="checkbox" checked={effective.includes(s.id)} onChange={() => toggleSpace(s.id)} /> {s.name}
          </label>
        ))}
        <span className="spacer" />
        {busy && <span className="muted"><Codicon name="loading" className="codicon-modifier-spin" /> {busy}</span>}
        {paused() === null && connected && <span className="muted" title="Memory changes while the game runs; pause it for a snapshot of one moment">running</span>}
        <button className="cd-tool" title="Read the folder again" onClick={() => void load()}><Codicon name="refresh" /></button>
      </div>
      {t === 'history' ? <AddressHistory snapshots={list} /> : (
        !list.length ? (
          <div className="snaps-empty muted">
            {snapshots === null ? 'Reading the snapshots…' : 'No snapshots of this game yet. Take one at a moment you want to keep or compare: before and after something changes in the game.'}
          </div>
        ) : (
          <div className="snaps-body">
            <div className="snaps-list">
              {list.map(s => <SnapshotCard key={s.dir} s={s} selected={s === current} onSelect={() => setSelected(s.dir)} />)}
            </div>
            {current && (
              <SnapshotDetail s={current} all={list} busy={!!busy} run={run}
                onChanged={next => { void load(); if (!next) { setSelected(null); } }} />
            )}
          </div>
        )
      )}
    </div>
  );
}

export function renderSnapshotManager() {
  return <SnapshotManager />;
}
