// The Address Editor, as Code Designer's: an address's instruction or bytes, its label and comment (Edit), its value in
// every snapshot (History), and what refers to it (References). Typing an instruction assembles it (Code.Assemble,
// when the emulator can); typing bytes shows what they disassemble to before they are written.

import { showInputBox } from '../../platform/quickInput';
import { showAddressHistory } from './snapshotManager';
import { addressHistory, defaultSnapshotSpaces, listSnapshots, takeSnapshot } from './snapshotStore';
import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { error as showError } from '../../platform/notifications';
import { cdp, description, hasCapability } from './consoleService';
import { fromBase64, hex, toBase64, type Cpu, type Instruction } from './cdp';
import { ReferencesTable } from './debugViews';
import { searchRange } from './disasmSearch';
import { labelAddress, labelAt } from './labels';
import { entriesByAddress, setUserLabel } from './labelSets';
import { refreshRegisters } from './debugModel';

type Tab = 'edit' | 'history' | 'refs';

/** Bytes as the editor shows them: one word in the CPU's byte order ("24020005"), or spaced bytes. */
export function bytesText(bytes: Uint8Array, bigEndian: boolean): string {
  if (bytes.length !== 4) { return [...bytes].map(b => hex(b, 2)).join(' ').toUpperCase(); }
  const ordered = bigEndian ? [...bytes] : [...bytes].reverse();
  return ordered.map(b => hex(b, 2)).join('').toUpperCase();
}

/** Bytes typed as a word ("24020005", "0x24020005") or spaced bytes ("05 00 02 24"); null when they are not hex. */
export function parseBytes(text: string, bigEndian: boolean): Uint8Array | null {
  const t = text.trim().replace(/^0x/i, '');
  if (!t) { return null; }
  if (/\s/.test(t)) {
    const parts = t.split(/\s+/);
    return parts.every(p => /^[0-9a-f]{1,2}$/i.test(p)) ? Uint8Array.from(parts.map(p => Number.parseInt(p, 16))) : null;
  }
  if (!/^[0-9a-f]{1,8}$/i.test(t)) { return null; }
  const word = Number.parseInt(t, 16) >>> 0;
  const out = new Uint8Array(4);
  new DataView(out.buffer).setUint32(0, word, !bigEndian);
  return out;
}

/** What `bytes` disassemble to as if at `address` (nothing is read from memory). */
export const disassemble = async (cpu: Cpu, address: number, bytes: Uint8Array): Promise<Instruction | undefined> =>
  (await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', {
    cpu: cpu.id, address: { space: cpu.code_space, address }, data: toBase64(bytes),
  })).instructions[0];

export function AddressEditor({ cpu, address, onClose }: { cpu: Cpu; address: number; onClose: () => void }) {
  const d = description();
  const digits = Math.max(4, Math.ceil(cpu.address_bits / 4));
  const [tab, setTab] = useState<Tab>('edit');
  const key = d ? labelAddress(d, cpu.code_space, address) : address;
  const own = entriesByAddress().get(address);
  const shownLabel = labelAt(cpu.code_space, key);
  // What is there now.
  const [current, setCurrent] = useState<{ bytes: Uint8Array; text: string } | null>(null);
  // The fields.
  const [instruction, setInstruction] = useState('');
  const [bytes, setBytes] = useState('');
  const [preview, setPreview] = useState('');
  const [problem, setProblem] = useState('');
  const [name, setName] = useState(own?.entry.name ?? shownLabel?.name ?? '');
  const [comment, setComment] = useState(own?.entry.comment ?? '');
  const [editing, setEditing] = useState<'instruction' | 'bytes' | null>(null);
  const canAssemble = hasCapability('code.assemble', cpu.id);

  useEffect(() => {
    let live = true;
    void (async () => {
      const reply = await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', { cpu: cpu.id, address: { space: cpu.code_space, address }, count: 1 });
      const line = reply.instructions[0];
      if (!live || !line) { return; }
      const b = fromBase64(line.bytes);
      const text = `${line.mnemonic} ${line.operands}`.trim();
      setCurrent({ bytes: b, text });
      setInstruction(text);
      setBytes(bytesText(b, cpu.big_endian));
      setPreview(text);
    })().catch(err => setProblem((err as Error).message));
    return () => { live = false; };
  }, [cpu.id, address]);

  // Typing an instruction assembles it; typing bytes disassembles them. Each fills the other field.
  useEffect(() => {
    if (editing !== 'instruction') { return; }
    if (!canAssemble) { setProblem('This emulator cannot assemble yet: type the bytes instead.'); return; }
    const timer = setTimeout(() => {
      cdp<{ data: string; errors: Array<{ column: number; message: string }> }>('Code', 'Assemble', { isa: cpu.isa, address, source: instruction })
        .then(reply => {
          if (reply.errors.length) { setProblem(reply.errors.map(e => (e.column ? `column ${e.column}: ${e.message}` : e.message)).join('; ')); return; }
          const b = fromBase64(reply.data);
          setBytes(bytesText(b, cpu.big_endian));
          setPreview(instruction.trim());
          setProblem('');
        })
        .catch(err => setProblem((err as Error).message));
    }, 200);
    return () => clearTimeout(timer);
  }, [instruction, editing]);
  useEffect(() => {
    if (editing !== 'bytes') { return; }
    const b = parseBytes(bytes, cpu.big_endian);
    if (!b) { setProblem('The bytes are hex: a word like 24020005, or bytes like 05 00 02 24.'); return; }
    const timer = setTimeout(() => {
      disassemble(cpu, address, b)
        .then(line => { const text = line ? `${line.mnemonic} ${line.operands}`.trim() : ''; setPreview(text); setInstruction(text); setProblem(''); })
        .catch(err => setProblem((err as Error).message));
    }, 150);
    return () => clearTimeout(timer);
  }, [bytes, editing]);

  const save = async () => {
    const b = parseBytes(bytes, cpu.big_endian);
    if (!b) { setProblem('The bytes are not hex.'); return; }
    try {
      if (!current || toBase64(b) !== toBase64(current.bytes)) {
        await cdp('Memory', 'Write', { address: { space: cpu.code_space, address }, data: toBase64(b) });
      }
      if (name.trim() !== (own?.entry.name ?? shownLabel?.name ?? '') || comment.trim() !== (own?.entry.comment ?? '')) {
        await setUserLabel(cpu.code_space, key, name, undefined, comment);
      }
      void refreshRegisters(cpu.id);
      onClose();
    } catch (err) {
      showError(`Saving 0x${hex(address, digits).toUpperCase()}: ${(err as Error).message}`);
    }
  };

  const keys = (next?: () => void) => (e: { key: string; preventDefault(): void }) => {
    if (e.key === 'Escape') { e.preventDefault(); onClose(); }
    if (e.key === 'Enter') { e.preventDefault(); if (next) { next(); } else { void save(); } }
  };
  const range = d ? searchRange(d, cpu.code_space, address) : undefined;

  return (
    <div className="ae-backdrop" onMouseDown={e => { if (e.target === e.currentTarget) { onClose(); } }}>
      <div className="ae-box" role="dialog" aria-label="Address Editor" onKeyDown={e => { if (e.key === 'Escape') { onClose(); } }}>
        <div className="ae-head">
          <span className="ae-title">Address Editor</span>
          <code className="cd-addr">0x{hex(address, digits).toUpperCase()}</code>
          {shownLabel && <span className="cd-label">{shownLabel.name}</span>}
          <span className="spacer" />
          <button className="action" title="Close (Escape)" onClick={onClose}><Codicon name="close" /></button>
        </div>
        <div className="cd-tabs">
          {(['edit', 'history', 'refs'] as Tab[]).map(t => (
            <button key={t} className={`cd-tab${tab === t ? ' active' : ''}`} onClick={() => setTab(t)}>
              {t === 'edit' ? 'Edit' : t === 'history' ? 'History' : 'References'}
            </button>
          ))}
        </div>
        {tab === 'edit' && (
          <div className="ae-body">
            <div className="ae-summary">
              <span>Bytes</span><code>{current ? bytesText(current.bytes, cpu.big_endian) : '--------'}</code>
              <span>Now</span><code>{current?.text ?? '…'}</code>
            </div>
            <label className="ae-field">
              <span>Instruction</span>
              <input className="input" value={instruction} spellCheck={false} autoFocus placeholder="addiu v0, zero, 5"
                onChange={e => { setEditing('instruction'); setInstruction(e.target.value); }} onKeyDown={keys()} />
            </label>
            <label className="ae-field">
              <span>Bytes (hex)</span>
              <input className="input" value={bytes} spellCheck={false} placeholder="24020005"
                onChange={e => { setEditing('bytes'); setBytes(e.target.value); }} onKeyDown={keys()} />
            </label>
            <div className="ae-preview"><span className="muted">Becomes </span><code>{preview || '—'}</code></div>
            <label className="ae-field">
              <span>Label</span>
              <input className="input" value={name} spellCheck={false} placeholder="Name (empty to remove your label)" onChange={e => setName(e.target.value)} onKeyDown={keys()} />
            </label>
            <label className="ae-field">
              <span>Comment</span>
              <input className="input" value={comment} placeholder="What it is, and the evidence" onChange={e => setComment(e.target.value)} onKeyDown={keys()} />
            </label>
            {problem && <div className="ae-problem">{problem}</div>}
            <div className="ae-actions">
              <button className="cd-tool active" onClick={() => void save()}>Save</button>
              <button className="cd-tool" onClick={onClose}>Cancel</button>
            </div>
          </div>
        )}
        {tab === 'history' && <History cpu={cpu} address={address} current={current?.bytes} />}
        {tab === 'refs' && (range
          ? <div className="ae-refs"><ReferencesTable cpu={cpu} target={address} range={range} /></div>
          : <div className="run-empty"><p>Nothing here can be searched for references.</p></div>)}
      </div>
    </div>
  );
}

interface HistoryValue { snapshot: { id: string; name: string; frame: number; taken_ms: number }; data: string }

/** A row of History: a snapshot saved on disk, or one the emulator keeps for this session. */
interface HistoryRow { key: string; name: string; frame?: number; taken: number; bytes: Uint8Array; text: string; saved: boolean }

/**
 * The address in every snapshot holding it (those saved by the Snapshot Manager and the emulator's own), oldest
 * first, with what each value disassembles to, and the value now.
 */
function History({ cpu, address, current }: { cpu: Cpu; address: number; current?: Uint8Array }) {
  const [rows, setRows] = useState<HistoryRow[] | null>(null);
  const [problem, setProblem] = useState('');
  const [taken, setTaken] = useState(0);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    void (async () => {
      const serial = description()?.game?.serial;
      const saved = await addressHistory(await listSnapshots(serial), cpu.code_space, address, 4).catch(() => []);
      const kept = hasCapability('snapshots.history')
        ? (await cdp<{ values: HistoryValue[] }>('Snapshots', 'History', { range: { space: cpu.code_space, address, length: 4 } }).catch(() => ({ values: [] }))).values
        : [];
      const all = [
        ...saved.map(e => ({ key: e.snapshot.dir, name: e.snapshot.name, frame: e.snapshot.frame, taken: e.snapshot.taken, bytes: e.data, saved: true })),
        ...kept.map(v => ({ key: v.snapshot.id, name: v.snapshot.name, frame: Number(v.snapshot.frame), taken: Number(v.snapshot.taken_ms), bytes: fromBase64(v.data), saved: false })),
      ].sort((x, y) => x.taken - y.taken);
      const withText = await Promise.all(all.map(async r => {
        const line = await disassemble(cpu, address, r.bytes).catch(() => undefined);
        return { ...r, text: line ? `${line.mnemonic} ${line.operands}`.trim() : '' };
      }));
      if (live) { setRows(withText); setProblem(''); }
    })().catch(err => { if (live) { setProblem((err as Error).message); } });
    return () => { live = false; };
  }, [address, taken]);
  const take = async () => {
    setBusy(true);
    try {
      const name = await showInputBox({ title: 'Name the snapshot', placeholder: 'What is happening in the game', value: `Snapshot at ${new Date().toLocaleTimeString()}` });
      if (name !== undefined) { await takeSnapshot(name.trim() || 'Snapshot', defaultSnapshotSpaces()); setTaken(n => n + 1); }
    } catch (err) { setProblem((err as Error).message); } finally { setBusy(false); }
  };
  const now = current ? bytesText(current, cpu.big_endian) : '';
  return (
    <div className="ae-body ae-history">
      <div className="ae-history-head">
        <span className="muted">The value here in each snapshot, oldest first.</span>
        <span className="spacer" />
        <button className="cd-tool" title="Every snapshot, with screenshots, in the Snapshot Manager" onClick={() => showAddressHistory(cpu.id, address)}><Codicon name="history" /><span>Snapshot Manager</span></button>
        <button className="cd-tool" disabled={busy} title="Save the game's memory and screen as a snapshot" onClick={() => void take()}><Codicon name="device-camera" /><span>{busy ? 'Taking…' : 'Take Snapshot'}</span></button>
      </div>
      {problem && <div className="ae-problem">{problem}</div>}
      {rows && !rows.length && <div className="muted ae-empty">No snapshots hold this address yet. Take one, let the game run, and take another.</div>}
      {rows && rows.length > 0 && (
        <table className="cd-table">
          <thead><tr><th>Value</th><th>Disassembly</th><th>Snapshot</th><th className="num">Frame</th><th>Taken</th></tr></thead>
          <tbody>
            {rows.map(r => {
              const value = bytesText(r.bytes, cpu.big_endian);
              return (
                <tr key={r.key} className={value !== now ? 'ae-changed' : ''} title={value !== now ? 'Differs from the value now' : 'Same as now'}>
                  <td className="cd-table-address">{value}</td>
                  <td>{r.text}</td>
                  <td className="cd-table-name">{r.name}{!r.saved && <span className="muted"> (this session)</span>}</td>
                  <td className="num">{r.frame ?? ''}</td>
                  <td className="muted">{r.taken ? new Date(r.taken).toLocaleString() : ''}</td>
                </tr>
              );
            })}
            <tr className="ae-now"><td className="cd-table-address">{now}</td><td colSpan={4} className="muted">now</td></tr>
          </tbody>
        </table>
      )}
    </div>
  );
}

