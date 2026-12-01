// The Memory editor: any memory space the target describes, as hex and text, 16 bytes a row. Spaces can be
// 4 GiB, so rows are paged (wheel, keys, Go to) instead of one giant scroll area. Bytes that cannot be read
// show as ??; writable spaces take typed hex. Refreshes on every pause, and every half second while running
// when Live is on; bytes that changed since the last read are highlighted. On a device register the target
// describes, a panel names it and decodes its fields.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { showContextMenu } from '../../platform/contextMenu';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { CdpError, cdp, description, pauseCount, paused, status } from './consoleService';
import { addressDigits, addWatchpoint, asciiOf, parseAddress, typeNibble } from './debugModel';
import { showDisassembly } from './disassemblyEditor';
import { fromBase64, hex, toBase64, type MemorySpace, type Region } from './cdp';
import { decodeFields, fieldText, registerAt, registerBytes, valueOf, type RegisterHit } from './hardwareMap';

export const MEMORY = 'console.memory';
const ROW = 20;
const COLUMNS = 16;
const LIVE_MS = 500;

export const memoryRequest = signal<{ space: string; address: number; serial: number } | null>(null);
let serial = 0;

export function showMemory(space?: string, address?: number): void {
  editors.openEditor({ typeId: MEMORY, resource: 'console-memory', title: 'Memory', icon: 'database' });
  if (space !== undefined && address !== undefined) { memoryRequest.set({ space, address, serial: ++serial }); }
}

/** The innermost described region containing an address. */
export function regionAt(regions: Region[], address: number): Region | undefined {
  for (const r of regions) {
    if (address >= r.start && address < r.start + r.length) { return regionAt(r.children, address) ?? r; }
  }
  return undefined;
}

interface Page { address: number; data: Uint8Array; unreadable: Array<[number, number]> }

function readable(page: Page, offset: number): boolean {
  return !page.unreadable.some(([from, length]) => offset >= from && offset < from + length);
}

function MemoryView() {
  const d = description();
  const connected = status().state === 'connected';
  const spaces = d?.spaces ?? [];
  const [spaceId, setSpaceId] = useState('');
  const space: MemorySpace | undefined = spaces.find(s => s.id === spaceId) ?? spaces.find(s => s.kind === 'SPACE_KIND_MEMORY') ?? spaces[0];
  const [topRow, setTopRow] = useState(0);
  const [rows, setRows] = useState(24);
  const [page, setPage] = useState<Page | null>(null);
  const [changed, setChanged] = useState<Set<number>>(new Set());
  const [cursor, setCursor] = useState<number | null>(null);
  const [nibbleHigh, setNibbleHigh] = useState(true);
  const [live, setLive] = useState(false);
  const [goto, setGoto] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  const host = useRef<HTMLDivElement>(null);
  const previous = useRef<Page | null>(null);
  const pauses = pauseCount();
  const isPaused = !!paused();
  const request = memoryRequest();

  const totalRows = space ? Math.ceil(space.size / COLUMNS) : 0;
  const clampRow = (row: number) => Math.max(0, Math.min(Math.max(0, totalRows - rows + 1), row));

  useLayoutEffect(() => {
    const el = host.current;
    if (!el) { return; }
    const fit = () => setRows(Math.max(4, Math.floor(el.clientHeight / ROW)));
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(el);
    return () => observer.disconnect();
  }, [connected]);

  useEffect(() => {
    if (!request) { return; }
    setSpaceId(request.space);
    setTopRow(Math.floor(request.address / COLUMNS));
    setCursor(request.address);
  }, [request?.serial]);

  const read = async () => {
    if (!space) { return; }
    const address = topRow * COLUMNS;
    const length = Math.min(rows * COLUMNS, Math.max(0, space.size - address));
    if (length <= 0) { setPage(null); return; }
    try {
      const reply = await cdp<{ data: string; unreadable: Array<{ offset: number; length: number }> }>('Memory', 'Read', {
        range: { space: space.id, address, length }, peek: true,
      });
      const next: Page = { address, data: fromBase64(reply.data), unreadable: reply.unreadable.map(u => [u.offset, u.length]) };
      const before = previous.current;
      const diff = new Set<number>();
      if (before && before.address === next.address) {
        next.data.forEach((b, i) => { if (i < before.data.length && before.data[i] !== b) { diff.add(address + i); } });
      }
      previous.current = next;
      setChanged(diff);
      setPage(next);
      setProblem(null);
    } catch (err) {
      setProblem(err instanceof CdpError && err.unimplemented ? 'This space cannot be read.' : (err as Error).message);
    }
  };

  useEffect(() => { previous.current = null; }, [space?.id, topRow]);
  useEffect(() => { void read(); }, [space?.id, topRow, rows, pauses, connected]);
  useEffect(() => {
    if (!live || isPaused || !connected) { return; }
    const timer = setInterval(() => void read(), LIVE_MS);
    return () => clearInterval(timer);
  }, [live, isPaused, connected, space?.id, topRow, rows]);

  const writeByte = async (address: number, value: number) => {
    if (!space) { return; }
    try {
      await cdp('Memory', 'Write', { address: { space: space.id, address }, data: toBase64(new Uint8Array([value])) });
      await read();
    } catch (err) { showError(`Write: ${(err as Error).message}`); }
  };

  const moveCursor = (to: number) => {
    if (!space) { return; }
    const c = Math.max(0, Math.min(space.size - 1, to));
    setCursor(c);
    setNibbleHigh(true);
    const row = Math.floor(c / COLUMNS);
    if (row < topRow) { setTopRow(clampRow(row)); }
    else if (row >= topRow + rows) { setTopRow(clampRow(row - rows + 1)); }
  };

  if (!d) { return <div className="editor-message">No emulator is connected. Start one from Run and Debug, or open a memory dump (Run: Open Memory Dump…).</div>; }
  if (!space) { return <div className="editor-message">This emulator describes no memory.</div>; }

  const digits = addressDigits(space.base + space.size);
  const region = regionAt(space.regions, (cursor ?? topRow * COLUMNS));

  return (
    <div className="memview">
      <div className="disasm-toolbar">
        <select className="select" value={space.id} aria-label="Memory space"
          onChange={e => { setSpaceId(e.target.value); setTopRow(0); setCursor(null); }}>
          {spaces.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}
        </select>
        <input className="input disasm-goto" placeholder="Go to address…" value={goto} spellCheck={false}
          onChange={e => setGoto(e.target.value)}
          onKeyDown={e => {
            if (e.key !== 'Enter') { return; }
            const a = parseAddress(goto);
            if (a === null || a >= space.size) { info(`Type an address in ${space.name} (0 to 0x${(space.size - 1).toString(16)}).`); return; }
            setTopRow(clampRow(Math.floor(a / COLUMNS) - 2));
            setCursor(a);
          }} />
        <button className={`action${live ? ' checked' : ''}`} title="Live: refresh while running" onClick={() => setLive(!live)}><Codicon name="eye" /></button>
        <button className="action" title="Refresh" onClick={() => void read()}><Codicon name="refresh" /></button>
        <span className="muted">{region ? `${region.name}${region.view ? ` · ${region.view}` : ''}` : ''}{space.writable ? '' : ' · read-only'}</span>
      </div>
      {problem && <div className="disasm-problem">{problem}</div>}
      <div className="memview-head">
        <span className="memview-address" style={{ width: `${digits + 1}ch` }} />
        {Array.from({ length: COLUMNS }, (_, i) => <span key={i} className="memview-byte">{i.toString(16).toUpperCase().padStart(2, '0')}</span>)}
      </div>
      <div className="memview-rows" ref={host} tabIndex={0}
        onWheel={e => setTopRow(r => clampRow(r + Math.sign(e.deltaY) * 3))}
        onKeyDown={e => {
          const move: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: COLUMNS, ArrowUp: -COLUMNS, PageDown: COLUMNS * (rows - 1), PageUp: -COLUMNS * (rows - 1) };
          if (move[e.key] !== undefined) {
            e.preventDefault();
            if (cursor === null) { setTopRow(r => clampRow(r + Math.sign(move[e.key]) * (Math.abs(move[e.key]) >= COLUMNS ? Math.abs(move[e.key]) / COLUMNS : 0))); return; }
            moveCursor(cursor + move[e.key]);
            return;
          }
          if (cursor !== null && /^[0-9a-f]$/i.test(e.key) && space.writable && page) {
            e.preventDefault();
            const offset = cursor - page.address;
            if (offset < 0 || offset >= page.data.length) { return; }
            const value = typeNibble(page.data[offset], parseInt(e.key, 16), nibbleHigh);
            page.data[offset] = value;
            if (nibbleHigh) { setNibbleHigh(false); setPage({ ...page }); }
            else { void writeByte(cursor, value); moveCursor(cursor + 1); }
          }
        }}>
        {page && Array.from({ length: Math.ceil(page.data.length / COLUMNS) }, (_, row) => {
          const rowAddress = page.address + row * COLUMNS;
          const bytes = page.data.subarray(row * COLUMNS, row * COLUMNS + COLUMNS);
          return (
            <div key={rowAddress} className="memview-row">
              <span className="memview-address" style={{ width: `${digits + 1}ch` }}>{hex(space.base + rowAddress, digits)}</span>
              {Array.from(bytes, (b, i) => {
                const address = rowAddress + i;
                const ok = readable(page, address - page.address);
                return (
                  <span key={i}
                    className={`memview-byte${!ok ? ' unreadable' : ''}${changed.has(address) ? ' changed' : ''}${cursor === address ? ` cursor${nibbleHigh ? '' : ' low'}` : ''}`}
                    onClick={() => { setCursor(address); setNibbleHigh(true); host.current?.focus(); }}
                    onContextMenu={e => {
                      setCursor(address);
                      const cpu = d.cpus.find(c => space.cpus.includes(c.id)) ?? d.cpus[0];
                      showContextMenu(e, [
                        { label: 'Copy Address', run: () => void navigator.clipboard?.writeText(hex(space.base + address, digits)) },
                        { label: 'Show in Disassembly', disabled: !cpu || cpu.code_space !== space.id, run: () => showDisassembly(cpu!.id, address) },
                        null,
                        { label: 'Break on Write (4 bytes)', disabled: !cpu, run: () => void addWatchpoint(cpu!, space.id, address, 4, 'WRITE') },
                        { label: 'Break on Read (4 bytes)', disabled: !cpu, run: () => void addWatchpoint(cpu!, space.id, address, 4, 'READ') },
                      ]);
                    }}>
                    {ok ? b.toString(16).padStart(2, '0') : '??'}
                  </span>
                );
              })}
              <span className="memview-text">{Array.from(bytes, (b, i) => (readable(page, row * COLUMNS + i) ? asciiOf(b) : ' ')).join('')}</span>
            </div>
          );
        })}
      </div>
      {cursor !== null && <RegisterPanel hit={registerAt(space.regions, cursor)} page={page} />}
      <div className="memview-foot muted">
        {cursor !== null ? `${hex(space.base + cursor, digits)}${page && readable(page, cursor - page.address) && cursor >= page.address && cursor < page.address + page.data.length ? ` = ${valuesAt(page, cursor)}` : ''}` : `${space.name}: ${space.size.toLocaleString()} bytes`}
      </div>
    </div>
  );
}

const ACCESS: Record<string, string> = { IO_ACCESS_READ_ONLY: 'read-only', IO_ACCESS_WRITE_ONLY: 'write-only' };

/** The device register under the cursor: its name, and its fields decoded from the bytes read. */
function RegisterPanel({ hit, page }: { hit: RegisterHit | undefined; page: Page | null }) {
  if (!hit) { return null; }
  const { register, region } = hit;
  const from = page ? register.address - page.address : -1;
  const length = registerBytes(register);
  const inPage = page !== null && from >= 0 && from + length <= page.data.length;
  const ok = inPage && Array.from({ length }, (_, i) => readable(page, from + i)).every(Boolean);
  const value = ok ? valueOf(page.data.subarray(from, from + length)) : undefined;
  const access = ACCESS[register.access];
  return (
    <div className="memview-register">
      <div className="memview-register-head">
        <span className="memview-register-name">{register.name}</span>
        <span className="muted">{[register.description, region.name, `${register.bits}-bit`, access].filter(Boolean).join(' · ')}</span>
        {value !== undefined && <code className="memview-register-value">0x{value.toString(16).padStart(length * 2, '0')}</code>}
        {value === undefined && <span className="muted">{access === 'write-only' ? 'cannot be read back' : 'not read'}</span>}
      </div>
      {value !== undefined && register.fields.length > 0 && (
        <div className="memview-fields">
          {decodeFields(register, value).map(d => (
            <span key={d.field.name} className={`memview-field${d.value ? ' set' : ''}`}
              title={`${d.field.description}
bits ${d.field.lsb}${d.field.width > 1 ? `-${d.field.lsb + d.field.width - 1}` : ''}`}>
              {d.field.name} <code>{fieldText(d)}</code>
            </span>
          ))}
        </div>
      )}
    </div>
  );
}

/** The value at an address as u8, u16 and u32, in the space's byte order (little-endian here). */
function valuesAt(page: Page, address: number): string {
  const o = address - page.address;
  const d = page.data;
  const u8 = d[o];
  const u16 = o + 1 < d.length ? d[o] | (d[o + 1] << 8) : null;
  const u32 = o + 3 < d.length ? (d[o] | (d[o + 1] << 8) | (d[o + 2] << 16) | (d[o + 3] << 24)) >>> 0 : null;
  return [`u8 ${u8}`, u16 !== null ? `u16 ${u16}` : '', u32 !== null ? `u32 0x${u32.toString(16)} (${u32})` : ''].filter(Boolean).join(' · ');
}

export function renderMemory() {
  return <MemoryView />;
}
