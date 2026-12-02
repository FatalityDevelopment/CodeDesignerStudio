// The Packet Viewer, as Code Designer's: capture the emulator's network adapter (or open a .pcap), then read each
// packet as a table row, a layer tree and its bytes. What makes it Code Designer's is what the dissector knows:
// DNAS's TLS exchange and SCEA's Medius servers (SCERT records, Medius lobby messages, DME and SOCOM II game data),
// each layer saying what it is for, and the online flow (DNS, DNAS, MUIS, MAS, MLS, DME) the packet belongs to.

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { useSignals } from '../../base/signals';
import { showFileDialog } from '../../platform/fileDialog';
import { basename } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import { status as targetStatus } from '../console/consoleService';
import { VirtualList } from '../console/virtualList';
import * as editors from '../../workbench/editorService';
import {
  adapter, capturing, clearPackets, openPcap, packets, parseKey, problem, refreshStatus, savePcap, sessionKeys, setFilter, setSessionKeys,
  sourceFile, startCapture, stopCapture, type CaptureDirection, type Packet, type SessionKey,
} from './capture';
import { Composer } from './composer';
import { isNoise, type Layer } from './dissect';
import { PHASES, phaseAbout } from './explain';

export const PACKET_VIEWER = 'network.packetViewer';

interface ViewSettings { direction: CaptureDirection; filter: string; protocol: string; hideNoise: boolean; follow: boolean }
const SETTINGS_KEY = 'network.packetViewer';
const ROW = 20;

const DIRECTIONS: Array<{ value: CaptureDirection; label: string; title: string }> = [
  { value: 'NET_BOTH', label: 'Both', title: 'Frames the PS2 sends and receives' },
  { value: 'NET_TX', label: 'TX', title: 'Frames the PS2 sends' },
  { value: 'NET_RX', label: 'RX', title: 'Frames the PS2 receives' },
];

const CAPTURE_FILTERS = ['NET_TCP', 'NET_UDP', 'NET_ICMP', 'NET_ARP', 'NET_DNS', 'NET_DHCP'];

const hx = (b: number, digits = 2) => b.toString(16).toUpperCase().padStart(digits, '0');

function time(p: Packet, first: number): string {
  return ((p.timestampUs - first) / 1_000_000).toFixed(3);
}

/** Words that all match somewhere in the row (No., server, addresses, protocol, info, message names). */
function matches(p: Packet, words: string[]): boolean {
  if (!words.length) { return true; }
  const s = p.dissection.summary;
  const text = `${p.no} ${p.direction} ${s.server} ${s.source} ${s.destination} ${s.protocol} ${s.info} ${s.messages.join(' ')}`.toLowerCase();
  return words.every(w => text.includes(w));
}

export function showPacketViewer(): void {
  editors.openEditor({ typeId: PACKET_VIEWER, resource: 'network-packets', title: 'Packet Viewer', icon: 'radio-tower' });
}

/** The bytes as a hex dump: the selected layer highlighted, the rest coloured by the innermost layer covering them. */
function HexDump({ data, layers, selected, onPick }: { data: Uint8Array; layers: Layer[]; selected: number; onPick: (layer: number) => void }) {
  const owner = useMemo(() => {
    const at = new Int16Array(data.length).fill(-1);
    layers.forEach((l, i) => { for (let b = l.offset; b < Math.min(l.offset + l.length, data.length); b++) { at[b] = i; } });
    return at;
  }, [data, layers]);
  const sel = layers[selected];
  const inSel = (k: number) => !!sel && k >= sel.offset && k < sel.offset + sel.length;
  const rows = [];
  for (let i = 0; i < data.length; i += 16) {
    const cells = [];
    const chars = [];
    for (let j = 0; j < 16; j++) {
      const k = i + j;
      if (j === 8) { cells.push(<span key="gap" className="pv-hex-gap" />); }
      if (k >= data.length) { cells.push(<span key={j} className="pv-hex-byte" />); continue; }
      const b = data[k];
      const hl = inSel(k);
      const color = !hl && owner[k] >= 0 ? layers[owner[k]].color : undefined;
      const pick = () => { if (owner[k] >= 0) { onPick(owner[k]); } };
      cells.push(<span key={j} className={`pv-hex-byte${hl ? ' hl' : ''}`} style={{ color }} onClick={pick}>{hx(b)}</span>);
      chars.push(<span key={j} className={hl ? 'hl' : ''} style={{ color }} onClick={pick}>{b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : '.'}</span>);
    }
    rows.push(
      <div key={i} className="pv-hex-row">
        <span className="pv-hex-addr">{hx(i, 4)}</span>
        <span className="pv-hex-bytes">{cells}</span>
        <span className="pv-hex-ascii">{chars}</span>
      </div>,
    );
  }
  return <div className="pv-hex">{rows}</div>;
}

/** What the packet is for, then its layers (each one opens to its fields). */
function Detail({ packet, selected, onSelect }: { packet: Packet; selected: number; onSelect: (i: number) => void }) {
  const { layers, summary } = packet.dissection;
  // The message layers open, the headers around them (Ethernet, IP, TCP/UDP) closed.
  const firstOpen = Math.max(0, layers.findIndex((l, i) => i > 0 && !/^(Internet Protocol|Transmission Control|User Datagram)/.test(l.label)));
  const [closed, setClosed] = useState<Set<number>>(() => new Set(layers.map((_, i) => i).filter(i => i < firstOpen)));
  const phase = phaseAbout(summary.server);
  const toggle = (i: number) => setClosed(c => { const n = new Set(c); if (n.has(i)) { n.delete(i); } else { n.add(i); } return n; });
  return (
    <div className="pv-detail">
      <div className="pv-about">
        <div className="pv-about-head">
          <Codicon name="info" />
          <span>{summary.messages[0] ?? summary.protocol}</span>
          {phase && <span className="cd-badge" title={phase.about}>{phase.name}</span>}
          <span className="muted">{packet.direction === 'tx' ? 'sent by the PS2' : 'received by the PS2'}</span>
        </div>
        {summary.about && <div className="pv-about-text">{summary.about}</div>}
        {phase && <div className="pv-about-phase muted">{phase.about}</div>}
      </div>
      <div className="pv-tree">
        {layers.map((l, i) => {
          const open = !closed.has(i);
          return (
            <div key={i} className={`pv-layer${i === selected ? ' selected' : ''}`}>
              <div className="pv-layer-head" style={{ borderLeftColor: l.color }} onClick={() => { onSelect(i); toggle(i); }}>
                <Codicon name={open ? 'chevron-down' : 'chevron-right'} />
                <span className="pv-layer-label">{l.label}</span>
              </div>
              {open && (
                <div className="pv-layer-body">
                  {l.about && <div className="pv-layer-about">{l.about}</div>}
                  {l.fields.map((f, k) => (
                    <div key={k} className="pv-field"><span className="pv-field-name">{f.name}:</span> <span className="pv-field-value">{f.value}</span></div>
                  ))}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** The RC4 session keys encrypted SCERT records are read with: one per line, a name then 64 bytes of hex. */
function KeysPanel({ onClose }: { onClose: () => void }) {
  const [text, setText] = useState(() => sessionKeys().map(k => (k.name ? `${k.name}: ${k.hex}` : k.hex)).join('\n'));
  const lines = text.split(/\r?\n/).map(l => l.trim()).filter(Boolean);
  // "Name: hex" or just the hex.
  const parsed: SessionKey[] = lines.map(line => {
    const colon = line.search(/[:=]/);
    return colon < 0 ? { name: '', hex: line } : { name: line.slice(0, colon).trim(), hex: line.slice(colon + 1).trim() };
  });
  const bad = parsed.filter(k => !parseKey(k.hex)).length;
  const decrypted = packets().reduce((n, p) => n + (p.dissection.layers.some(l => l.fields.some(f => f.name === 'Encrypted' && f.value.includes('decrypted'))) ? 1 : 0), 0);
  return (
    <div className="pv-keys">
      <div className="pv-composer-head">
        <span className="pv-composer-title">Session Keys</span>
        <span className="muted">{decrypted ? `${decrypted} packet${decrypted === 1 ? '' : 's'} decrypted` : ''}</span>
        <span className="spacer" />
        <button className="action" title="Close" onClick={onClose}><Codicon name="close" /></button>
      </div>
      <div className="pv-note">
        Medius encrypts SCERT records with a 64-byte RC4 key per connection, sent RSA-encrypted in SERVER_CRYPTKEY_PEER.
        Paste keys here (from your server's log or the game's memory), one per line, optionally named first ("MLS: 01 02 …").
        Each encrypted record is tried with every key; the record's hash confirms the right one.
      </div>
      <textarea className="input pv-keys-input" spellCheck={false} value={text} onChange={e => setText(e.target.value)}
        placeholder="MAS: 3A 9F 00 … (64 bytes)" />
      {bad > 0 && <div className="pv-note error">{bad} line{bad === 1 ? ' is' : 's are'} not 64 bytes of hex.</div>}
      <div className="pv-composer-row">
        <button className="button" disabled={bad > 0} onClick={() => setSessionKeys(parsed)}>Use {parsed.length} key{parsed.length === 1 ? '' : 's'}</button>
      </div>
    </div>
  );
}

/** The online flow: each server a game talks to, how many packets went to it, and a click to show only those. */
function Flow({ counts, onPick, current }: { counts: Map<string, number>; onPick: (server: string) => void; current: string }) {
  return (
    <div className="pv-flow" aria-label="Online flow">
      {PHASES.map((p, i) => (
        <span key={p.id} className="pv-flow-step">
          {i > 0 && <Codicon name="arrow-small-right" />}
          <button className={`pv-flow-button${current === p.id ? ' on' : ''}${counts.get(p.id) ? '' : ' none'}`} title={p.about}
            onClick={() => onPick(current === p.id ? '' : p.id)}>
            {p.id}<span className="pv-flow-count">{counts.get(p.id) ?? 0}</span>
          </button>
        </span>
      ))}
    </div>
  );
}

export function PacketViewer() {
  useSignals();
  const [view, setView] = useState<ViewSettings>(() => loadJson(SETTINGS_KEY, { direction: 'NET_BOTH', filter: '', protocol: '', hideNoise: false, follow: true }));
  const update = (patch: Partial<ViewSettings>) => setView(v => { const n = { ...v, ...patch }; saveJson(SETTINGS_KEY, n); return n; });
  const [server, setServer] = useState('');
  const [selectedNo, setSelectedNo] = useState<number | null>(null);
  const [layer, setLayer] = useState(-1);
  const [captureFilter, setCaptureFilter] = useState({ kind: 'none', value: '' });
  const [busy, setBusy] = useState(false);
  const [side, setSide] = useState<'' | 'composer' | 'keys'>(() => loadJson<'' | 'composer' | 'keys'>('network.packetViewer.side', ''));
  const toggleSide = (which: 'composer' | 'keys') => setSide(s => { const n = s === which ? '' : which; saveJson('network.packetViewer.side', n); return n; });
  const tableRef = useRef<HTMLDivElement>(null);
  const connected = targetStatus().state === 'connected';

  useEffect(() => { void refreshStatus(); }, [connected]);

  const all = packets();
  const first = all[0]?.timestampUs ?? 0;
  const words = view.filter.toLowerCase().split(/\s+/).filter(Boolean);
  const visible = useMemo(() => all.filter(p => {
    const s = p.dissection.summary;
    return (!view.protocol || s.protocol === view.protocol) && (!server || s.server === server)
      && (!view.hideNoise || !isNoise(s.info)) && matches(p, words);
  }), [all, view.protocol, server, view.hideNoise, view.filter]);
  const protocols = useMemo(() => [...new Set(all.map(p => p.dissection.summary.protocol))].sort(), [all]);
  const counts = useMemo(() => {
    const m = new Map<string, number>();
    for (const p of all) { const s = p.dissection.summary.server; if (s) { m.set(s, (m.get(s) ?? 0) + 1); } }
    return m;
  }, [all]);

  const selectedIndex = visible.findIndex(p => p.no === selectedNo);
  const selected = selectedIndex >= 0 ? visible[selectedIndex] : null;
  const followIndex = view.follow && capturing() && selectedNo === null ? visible.length - 1 : selectedIndex;

  const select = (p: Packet | undefined) => {
    if (!p) { return; }
    setSelectedNo(p.no);
    // Start on the innermost layer: the message, not the Ethernet header.
    setLayer(p.dissection.layers.length - 1);
  };

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    try { await work(); } catch (err) { showError((err as Error).message); } finally { setBusy(false); }
  };

  const open = () => run(async () => {
    const path = await showFileDialog({ title: 'Open a packet capture', filters: [{ label: 'Packet captures', extensions: ['pcap', 'cap'] }], key: 'network:pcap' });
    if (!path) { return; }
    const n = await openPcap(path);
    setSelectedNo(null);
    info(`Opened ${n.toLocaleString()} packet${n === 1 ? '' : 's'} from ${basename(path)}.`);
  });
  const save = () => run(async () => {
    const path = await showFileDialog({ title: 'Save the capture', save: true, filters: [{ label: 'Packet captures', extensions: ['pcap'] }], key: 'network:pcap' });
    if (!path) { return; }
    await savePcap(path, visible);
    info(`Saved ${visible.length.toLocaleString()} packet${visible.length === 1 ? '' : 's'} to ${basename(path)}.`);
  });
  const applyFilter = () => run(async () => {
    const { kind, value } = captureFilter;
    if (kind === 'port' && !(Number(value) >= 0 && Number(value) < 65536 && value.trim())) { throw new Error('A port is 0 to 65535.'); }
    if (kind === 'ip' && !/^\d{1,3}(\.\d{1,3}){3}$/.test(value.trim())) { throw new Error('An address is a dotted quad, like 192.168.1.10.'); }
    await setFilter(kind === 'protocol' ? { protocol: value || 'NET_TCP' } : kind === 'port' ? { port: Number(value) } : kind === 'ip' ? { ip: value.trim() } : null);
    info(kind === 'none' ? 'The emulator captures every frame.' : 'The emulator captures only matching frames.');
  });

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Home' && e.key !== 'End') { return; }
    e.preventDefault();
    const i = e.key === 'Home' ? 0 : e.key === 'End' ? visible.length - 1 : Math.max(0, Math.min(visible.length - 1, selectedIndex + (e.key === 'ArrowDown' ? 1 : -1)));
    select(visible[i]);
  };

  const a = adapter();
  const live = capturing();
  return (
    <div className="pv">
      <div className="cd-toolbar pv-toolbar">
        {live
          ? <button className="button" disabled={busy} onClick={() => run(stopCapture)}><Codicon name="debug-stop" /> Stop</button>
          : <button className="button" disabled={busy || !connected || !a?.attached} title={problem() || 'Capture the network adapter\'s frames'}
            onClick={() => run(() => startCapture(view.direction))}><Codicon name="record" /> Capture</button>}
        <div className="pv-seg" role="group" aria-label="Direction">
          {DIRECTIONS.map(d => (
            <button key={d.value} className={view.direction === d.value ? 'on' : ''} title={d.title} disabled={live} onClick={() => update({ direction: d.value })}>{d.label}</button>
          ))}
        </div>
        <span className="pv-sep" />
        <button className="action" title="Open a .pcap file" onClick={open}><Codicon name="folder-opened" /></button>
        <button className="action" title="Save the packets shown as .pcap" disabled={!visible.length} onClick={save}><Codicon name="save" /></button>
        <button className="action" title="Clear" disabled={!all.length} onClick={() => { clearPackets(); setSelectedNo(null); }}><Codicon name="clear-all" /></button>
        {sourceFile() && <span className="cd-badge" title={sourceFile()}>{basename(sourceFile())}</span>}
        <span className="pv-sep" />
        <span className="muted" title="Which frames the emulator queues for the capture">Capture filter</span>
        <select className="select" value={captureFilter.kind} onChange={e => setCaptureFilter({ kind: e.target.value, value: e.target.value === 'protocol' ? 'NET_TCP' : '' })}>
          <option value="none">None</option>
          <option value="protocol">Protocol</option>
          <option value="port">Port</option>
          <option value="ip">Address</option>
        </select>
        {captureFilter.kind === 'protocol' && (
          <select className="select" value={captureFilter.value} onChange={e => setCaptureFilter({ kind: 'protocol', value: e.target.value })}>
            {CAPTURE_FILTERS.map(p => <option key={p} value={p}>{p.slice(4)}</option>)}
          </select>
        )}
        {(captureFilter.kind === 'port' || captureFilter.kind === 'ip') && (
          <input className="input pv-narrow" placeholder={captureFilter.kind === 'port' ? 'Port' : 'IPv4 address'} value={captureFilter.value}
            onChange={e => setCaptureFilter({ ...captureFilter, value: e.target.value })} />
        )}
        <button className="button secondary" disabled={busy || !connected || !a?.attached} onClick={applyFilter}>Apply</button>
        <span className="spacer" />
        <button className={`action${side === 'keys' ? ' checked' : ''}`} title={`Session keys for encrypted records (${sessionKeys().length})`} onClick={() => toggleSide('keys')}><Codicon name="key" /></button>
        <button className={`action${side === 'composer' ? ' checked' : ''}`} title="Composer: build, edit and inject packets" onClick={() => toggleSide('composer')}><Codicon name="edit" /></button>
        {a?.attached && <span className="muted" title={`MAC ${a.mac}`}>PS2 {a.ip || '(no address yet)'} · {a.tx_packets.toLocaleString()} sent · {a.rx_packets.toLocaleString()} received{a.dropped ? ` · ${a.dropped.toLocaleString()} dropped` : ''}</span>}
      </div>
      {problem() && !all.length && <div className="pv-problem"><Codicon name="info" /> {problem()}</div>}
      <Flow counts={counts} current={server} onPick={setServer} />
      <div className="cd-toolbar pv-filters">
        <div className="pv-seg" role="group" aria-label="Protocol">
          <button className={!view.protocol ? 'on' : ''} onClick={() => update({ protocol: '' })}>All</button>
          {protocols.map(p => <button key={p} className={view.protocol === p ? 'on' : ''} onClick={() => update({ protocol: p })}>{p}</button>)}
        </div>
        <input className="input pv-search" type="search" placeholder="Filter: words match any column (MLS AccountLogin)" value={view.filter} onChange={e => update({ filter: e.target.value })} />
        <label className="pv-check" title="Hide bare TCP ACKs, echoes and DME pings">
          <input type="checkbox" checked={view.hideNoise} onChange={e => update({ hideNoise: e.target.checked })} /> Hide noise
        </label>
        <label className="pv-check" title="Keep the newest packet in view while capturing">
          <input type="checkbox" checked={view.follow} onChange={e => update({ follow: e.target.checked })} /> Follow
        </label>
        <span className="spacer" />
        <span className="muted">{visible.length === all.length ? `${all.length.toLocaleString()} packets` : `${visible.length.toLocaleString()} of ${all.length.toLocaleString()} packets`}</span>
      </div>
      <div className={`pv-body${side ? ' with-side' : ''}`}>
      <div className="pv-main">
        <div className="pv-table" ref={tableRef} tabIndex={0} onKeyDown={onKey}>
          <div className="pv-row pv-head">
            <span className="c-no">No.</span><span className="c-time">Time</span><span className="c-dir">Dir</span><span className="c-server">Server</span>
            <span className="c-addr">Source</span><span className="c-addr">Destination</span><span className="c-proto">Protocol</span><span className="c-len">Len</span><span className="c-info">Info</span>
          </div>
          {!all.length ? (
            <div className="pv-empty">
              <Codicon name="radio-tower" />
              <div>No packets yet</div>
              <div className="muted">Capture while the game is online, or open a .pcap file.</div>
            </div>
          ) : (
            <VirtualList className="pv-rows" items={visible} rowHeight={ROW} selectedIndex={followIndex} render={p => {
              const s = p.dissection.summary;
              return (
                <div className={`pv-row${p.no === selectedNo ? ' selected' : ''} ${p.direction}`} onClick={() => select(p)} title={s.about || undefined}>
                  <span className="c-no">{p.no}</span><span className="c-time">{time(p, first)}</span>
                  <span className={`c-dir ${p.direction}`}>{p.direction.toUpperCase()}</span><span className="c-server">{s.server}</span>
                  <span className="c-addr">{s.source}</span><span className="c-addr">{s.destination}</span>
                  <span className={`c-proto p-${s.protocol.toLowerCase().replace(/[^a-z]/g, '')}`}>{s.protocol}</span>
                  <span className="c-len">{p.data.length}</span><span className="c-info">{s.info}</span>
                </div>
              );
            }} />
          )}
        </div>
        <div className="pv-bottom">
          {selected ? (
            <>
              <Detail key={selected.no} packet={selected} selected={layer} onSelect={setLayer} />
              <HexDump data={selected.data} layers={selected.dissection.layers} selected={layer} onPick={setLayer} />
            </>
          ) : <div className="pv-empty muted">Select a packet to see its layers, what it is for, and its bytes.</div>}
        </div>
      </div>
      {side === 'composer' && <Composer selected={selected} onClose={() => toggleSide('composer')} />}
      {side === 'keys' && <KeysPanel onClose={() => toggleSide('keys')} />}
      </div>
    </div>
  );
}
