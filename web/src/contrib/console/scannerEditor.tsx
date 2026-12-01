// The Cheat Scanner, as Code Designer's: a Cheat Engine-style first scan / next scan for values in memory, run in the
// emulator (CDP's Search, so memory never leaves it), with the results' values now, write a value, open an address
// in Memory, copy results as cheat codes, and look for pointer chains that lead to a result.

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { writeCodes } from '../../platform/cheats';
import { error as showError, info } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { cdp, description, hasCapability, status } from './consoleService';
import { hex, toBase64, type Address, type MemorySpace, type Value } from './cdp';
import {
  COMPARES, encodeValue, formatValue, isPattern, PATTERN_COMPARES, SCAN_TYPES, ScanValueError, searchValues, valueBytes,
  wireType, type ScanCompare, type ScanType,
} from './scanner';
import { showMemory } from './memoryEditor';

export const SCANNER = 'console.scanner';
const PAGE = 100;

interface SearchResult { address: Address; value?: Value | null; previous?: Value | null }
interface Session { type: ScanType; space: string; hex: boolean; results: number; scans: number; message: string }
interface Chain { base: Address; offsets: Array<number | string> }

const session = signal<Session | null>(null);
const form = signal({
  type: 'u32' as ScanType, compare: 'equal' as ScanCompare, value: '', value2: '', hex: false, aligned: true,
  space: '', start: '', end: '',
});

export function showScanner(): void {
  editors.openEditor({ typeId: SCANNER, resource: 'console-scanner', title: 'Cheat Scanner', icon: 'search' });
}

function scanSpaces(): MemorySpace[] {
  return (description()?.spaces ?? []).filter(s => s.size > 0 && s.size <= 64 * 1024 * 1024 && !/io|register/i.test(s.kind));
}

function Pointers({ target, onClose }: { target: Address; onClose: () => void }) {
  const [chains, setChains] = useState<Chain[] | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    setChains(null); setError('');
    cdp<{ chains?: Chain[] }>('Search', 'FindPointers', { target, max_depth: 3, max_offset: 0x1000, limit: 500 })
      .then(r => live && setChains(r.chains ?? []))
      .catch(err => live && setError((err as Error).message));
    return () => { live = false; };
  }, [target.space, target.address]);
  const text = (c: Chain) => `[${hex(Number(c.base.address))}]${c.offsets.map(Number).map((o, i, all) => (i < all.length - 1 ? ` → [+${o.toString(16).toUpperCase()}]` : ` + ${o.toString(16).toUpperCase()}`)).join('')}`;
  return (
    <div className="scan-pointers">
      <div className="scan-pointers-head">
        <b>Pointers to {hex(target.address)}</b>
        <span className="muted">{chains ? `${chains.length.toLocaleString()} chain${chains.length === 1 ? '' : 's'}` : error ? '' : 'Looking…'}</span>
        <span className="spacer" />
        {chains?.length ? <button className="link-button" onClick={() => void navigator.clipboard.writeText(chains.map(text).join('\n')).then(() => info('Copied the chains.'))}>Copy</button> : null}
        <button className="action" title="Close" onClick={onClose}><Codicon name="close" /></button>
      </div>
      {error && <div className="muted">{error}</div>}
      <div className="scan-pointers-list">
        {chains?.map((c, i) => <div key={i}><code>{text(c)}</code></div>)}
        {chains && !chains.length && <div className="muted">No chains of up to 3 pointers lead here from static memory.</div>}
      </div>
    </div>
  );
}

function Scanner() {
  const connected = status().state === 'connected';
  const d = description();
  const s = session();
  const f = form();
  const [busy, setBusy] = useState('');
  const [offset, setOffset] = useState(0);
  const [rows, setRows] = useState<SearchResult[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [pointersOf, setPointersOf] = useState<Address | null>(null);
  const spaces = scanSpaces();
  const space = spaces.find(x => x.id === f.space) ?? spaces.find(x => x.id === 'ee-ram') ?? spaces[0];
  const set = (patch: Partial<typeof f>) => form.set({ ...f, ...patch });
  const first = !s;
  const compares = COMPARES.filter(c => (first ? c.first : c.next) && (!isPattern(s?.type ?? f.type) || PATTERN_COMPARES.has(c.id)));
  const compare = compares.some(c => c.id === f.compare) ? f.compare : compares[0].id;
  const values = COMPARES.find(c => c.id === compare)?.values ?? 0;
  const type = s?.type ?? f.type;
  const bigEndian = !!spaces.find(x => x.id === (s?.space ?? space?.id))?.big_endian;

  const page = async (at: number) => {
    const r = await cdp<{ results?: SearchResult[]; total?: number | string }>('Search', 'Results', { offset: at, limit: PAGE });
    setRows(r.results ?? []);
    return Number(r.total ?? 0);
  };

  // The values now, while results show.
  useEffect(() => {
    if (!s || !connected || busy) { return; }
    const timer = setInterval(() => { void page(offset).catch(() => {}); }, 1000);
    return () => clearInterval(timer);
  }, [s, offset, connected, busy]);

  const run = async (what: string, work: () => Promise<void>) => {
    setBusy(what);
    try { await work(); } catch (err) {
      if (err instanceof ScanValueError) { showError(err.message); } else { showError(`${what}: ${(err as Error).message}`); }
    } finally { setBusy(''); }
  };

  const scan = () => run(first ? 'First Scan' : 'Next Scan', async () => {
    const started = performance.now();
    const values = searchValues(compare, type, f.value, f.value2, { hex: f.hex, bigEndian });
    let reply: { results?: number | string; scans?: number };
    if (first) {
      if (!space) { throw new Error('The emulator has no memory to scan.'); }
      const start = f.start ? parseInt(f.start, 16) : 0;
      const end = f.end ? parseInt(f.end, 16) : space.size;
      if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) { throw new Error('The range\'s end must be past its start (hex).'); }
      reply = await cdp('Search', 'Start', {
        ranges: [{ space: space.id, address: start, length: end - start }],
        type: wireType(type), aligned: !isPattern(type) && f.aligned, ...values,
      });
    } else {
      reply = await cdp('Search', 'Next', values);
    }
    const results = Number(reply.results ?? 0);
    session.set({
      type, space: s?.space ?? space!.id, hex: f.hex, results, scans: reply.scans ?? 1,
      message: `${results.toLocaleString()} result${results === 1 ? '' : 's'} · ${((performance.now() - started) / 1000).toFixed(1)} s`,
    });
    setOffset(0);
    setSelected(new Set());
    await page(0);
  });

  const undo = () => run('Undo Scan', async () => {
    const reply = await cdp<{ results?: number | string; scans?: number }>('Search', 'Undo');
    const results = Number(reply.results ?? 0);
    session.set({ ...s!, results, scans: reply.scans ?? s!.scans - 1, message: `Back to ${results.toLocaleString()} results.` });
    setOffset(0);
    await page(0);
  });

  const reset = () => run('New Scan', async () => {
    await cdp('Search', 'End').catch(() => {});
    session.set(null);
    setRows([]);
    setSelected(new Set());
    setPointersOf(null);
  });

  const go = (to: number) => run('Results', async () => { setOffset(to); await page(to); });

  const write = (targets: SearchResult[]) => run('Write', async () => {
    const text = await showInputBox({
      title: targets.length === 1 ? `Write a value at ${hex(targets[0].address.address)}` : `Write a value at ${targets.length} addresses`,
      placeholder: SCAN_TYPES.find(t => t.id === type)?.label,
    });
    if (text === undefined) { return; }
    const bytes = encodeValue(text, type, { hex: s?.hex, bigEndian });
    for (const t of targets) { await cdp('Memory', 'Write', { address: t.address, data: toBase64(bytes) }); }
    info(`Wrote ${text} at ${targets.length} address${targets.length === 1 ? '' : 'es'}.`);
    await page(offset);
  });

  const keyOf = (r: SearchResult) => `${r.address.space}:${r.address.address}`;
  const chosen = rows.filter(r => selected.has(keyOf(r)));
  const consoleId = d?.system.id;
  const copyCodes = (targets: SearchResult[]) => {
    const lines: string[] = [];
    for (const t of targets) {
      const bytes = valueBytes(t.value) ?? valueBytes(t.previous);
      if (!bytes || !consoleId) { continue; }
      const codes = writeCodes(consoleId, t.address.space, Number(t.address.address), bytes);
      if (!codes) { info(`Codes cannot write ${t.address.space} on this console.`); return; }
      lines.push(...codes);
    }
    void navigator.clipboard.writeText(lines.join('\n')).then(
      () => info(`Copied ${lines.length} code${lines.length === 1 ? '' : 's'}.`),
      err => showError(`Copy as Codes: ${(err as Error).message}`),
    );
  };

  const shown = useMemo(() => rows.map(r => {
    const now = valueBytes(r.value);
    const before = valueBytes(r.previous);
    const opts = { hex: s?.hex, bigEndian };
    return { r, now: now ? formatValue(now, type, opts) : '?', before: before ? formatValue(before, type, opts) : '' };
  }), [rows, type, s?.hex, bigEndian]);

  if (!connected || !d) { return <div className="editor-message">No emulator is connected. Start one from Run and Debug to scan its memory.</div>; }
  if (!hasCapability('search')) { return <div className="editor-message">This emulator does not search memory (no Search service).</div>; }

  return (
    <div className="scan">
      <div className="scan-form">
        <div className="scan-row">
          <label className="scan-field"><span>Value type</span>
            <select className="select" value={type} disabled={!first} onChange={e => set({ type: e.target.value as ScanType })}>
              {SCAN_TYPES.map(t => <option key={t.id} value={t.id}>{t.label}</option>)}
            </select>
          </label>
          <label className="scan-field"><span>Scan</span>
            <select className="select" value={compare} onChange={e => set({ compare: e.target.value as ScanCompare })}>
              {compares.map(c => <option key={c.id} value={c.id}>{c.label}</option>)}
            </select>
          </label>
          {values >= 1 && (
            <label className="scan-field scan-value"><span>{values === 2 ? 'From' : 'Value'}</span>
              <input className="input mono" value={f.value} placeholder={isPattern(type) ? (type === 'bytes' ? 'DE AD ?? EF' : 'text') : f.hex ? 'hex' : '100'}
                onChange={e => set({ value: e.target.value })} onKeyDown={e => { if (e.key === 'Enter' && !busy) { void scan(); } }} />
            </label>
          )}
          {values === 2 && (
            <label className="scan-field scan-value"><span>To</span>
              <input className="input mono" value={f.value2} onChange={e => set({ value2: e.target.value })} onKeyDown={e => { if (e.key === 'Enter' && !busy) { void scan(); } }} />
            </label>
          )}
          {!isPattern(type) && !type.startsWith('f') && (
            <label className="scan-check" title="Values are typed and shown in hex"><input type="checkbox" checked={f.hex} disabled={!first} onChange={e => set({ hex: e.target.checked })} /> Hex</label>
          )}
        </div>
        <div className="scan-row">
          <label className="scan-field"><span>Memory</span>
            <select className="select" value={s?.space ?? space?.id} disabled={!first} onChange={e => set({ space: e.target.value, start: '', end: '' })}>
              {spaces.map(x => <option key={x.id} value={x.id}>{x.name}</option>)}
            </select>
          </label>
          <label className="scan-field scan-addr"><span>From</span>
            <input className="input mono" value={f.start} disabled={!first} placeholder="0" onChange={e => set({ start: e.target.value })} />
          </label>
          <label className="scan-field scan-addr"><span>To</span>
            <input className="input mono" value={f.end} disabled={!first} placeholder={space ? space.size.toString(16).toUpperCase() : ''} onChange={e => set({ end: e.target.value })} />
          </label>
          {!isPattern(type) && (
            <label className="scan-check" title="Only addresses aligned to the value's size (much faster)"><input type="checkbox" checked={f.aligned} disabled={!first} onChange={e => set({ aligned: e.target.checked })} /> Aligned</label>
          )}
          <span className="spacer" />
          <button className="button" disabled={!!busy} onClick={() => void scan()}><Codicon name="search" /> {first ? 'First Scan' : 'Next Scan'}</button>
          <button className="button secondary" disabled={!!busy || !s || s.scans < 2} onClick={() => void undo()}><Codicon name="discard" /> Undo</button>
          <button className="button secondary" disabled={!!busy || !s} onClick={() => void reset()}><Codicon name="clear-all" /> New Scan</button>
        </div>
      </div>
      <div className="scan-status">
        {busy ? <span className="muted"><Codicon name="loading" className="codicon-modifier-spin" /> {busy}…</span>
          : s ? <span>{s.message}{s.scans > 1 ? ` · scan ${s.scans}` : ''}</span>
            : <span className="muted">Choose what to look for and press First Scan. Then change the value in the game and Next Scan until few results are left.</span>}
        <span className="spacer" />
        {s && rows.length > 0 && (
          <>
            <button className="link-button" disabled={!chosen.length} onClick={() => void write(chosen)}>Write…</button>
            {consoleId && <button className="link-button" disabled={!chosen.length} onClick={() => copyCodes(chosen)}>Copy as Codes</button>}
            <span className="muted">{chosen.length ? `${chosen.length} selected` : ''}</span>
          </>
        )}
      </div>
      <div className="scan-body">
        <div className="scan-results">
          {s && (
            <table className="scan-table">
              <thead>
                <tr>
                  <th><input type="checkbox" checked={!!rows.length && chosen.length === rows.length} onChange={e => setSelected(new Set(e.target.checked ? rows.map(keyOf) : []))} /></th>
                  <th>Address</th><th>Value</th><th>Previous</th><th />
                </tr>
              </thead>
              <tbody>
                {shown.map(({ r, now, before }) => {
                  const key = keyOf(r);
                  return (
                    <tr key={key} className={selected.has(key) ? 'selected' : ''} onDoubleClick={() => void write([r])}>
                      <td><input type="checkbox" checked={selected.has(key)} onChange={e => {
                        const next = new Set(selected);
                        if (e.target.checked) { next.add(key); } else { next.delete(key); }
                        setSelected(next);
                      }} /></td>
                      <td><button className="link-button" title="Show in Memory" onClick={() => showMemory(r.address.space, Number(r.address.address))}>{hex(Number(r.address.address))}</button></td>
                      <td className={now !== before ? 'scan-changed' : ''}><code>{now}</code></td>
                      <td className="muted"><code>{before}</code></td>
                      <td className="scan-actions">
                        <button className="action" title="Write a value" onClick={() => void write([r])}><Codicon name="edit" /></button>
                        <button className="action" title="Find pointers to this address" onClick={() => setPointersOf({ space: r.address.space, address: Number(r.address.address) })}><Codicon name="references" /></button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
          {s && s.results > PAGE && (
            <div className="scan-pager">
              <button className="action" disabled={!!busy || offset === 0} title="Previous page" onClick={() => void go(Math.max(0, offset - PAGE))}><Codicon name="chevron-left" /></button>
              <span className="muted">{(offset + 1).toLocaleString()}–{Math.min(offset + PAGE, s.results).toLocaleString()} of {s.results.toLocaleString()}</span>
              <button className="action" disabled={!!busy || offset + PAGE >= s.results} title="Next page" onClick={() => void go(offset + PAGE)}><Codicon name="chevron-right" /></button>
            </div>
          )}
        </div>
        {pointersOf && <Pointers target={pointersOf} onClose={() => setPointersOf(null)} />}
      </div>
    </div>
  );
}

export function renderScanner() {
  return <Scanner />;
}
