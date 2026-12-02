// The Packet Viewer's composer, as Code Designer's: take a captured frame (or pasted hex), build a message from the
// catalog into it (encrypted with a session key if you like), see how it dissects, and put it on the adapter's
// wire: to the PS2 as if a server sent it, or out from the PS2.

import { useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { useSignals } from '../../base/signals';
import { status as targetStatus } from '../console/consoleService';
import { dissectFrame, inject, parseKey, sessionKeys, type Packet } from './capture';
import { APP_RECORDS, PROTOCOLS, encodeMessage, fixFrame, locatePayload, messageCatalog, parseHex, replacePayload, wrapScert, type CatalogEntry, type CatalogField, type Protocol } from './compose';

interface Settings { direction: 'rx' | 'tx'; fix: boolean; protocol: Protocol }
const SETTINGS_KEY = 'network.composer';

const hex2 = (n: number) => n.toString(16).toUpperCase().padStart(2, '0');
const toHex = (b: Uint8Array) => Array.from({ length: Math.ceil(b.length / 16) }, (_, i) => Array.from(b.subarray(i * 16, i * 16 + 16), hex2).join(' ')).join('\n');
const keyOf = (e: CatalogEntry) => `${e.protocol}:${e.id}`;

function hint(f: CatalogField): string {
  const size = f.type === 'cstr' || f.type === 'hex' ? 'the rest' : `${f.length} B`;
  return `${f.type} @${f.offset}, ${size}${f.auto ? `, auto: ${f.auto}` : ''}${f.optional ? ', optional' : ''}`;
}

/** The record a message goes in by default: game data relayed to players, lobby messages to or from the server. */
function defaultRecord(protocol: Protocol, direction: 'rx' | 'tx'): number {
  const game = protocol === 'Game' || protocol === 'DME';
  return game ? (direction === 'tx' ? 0x02 : 0x03) : (direction === 'tx' ? 0x0b : 0x0a);
}

interface LogLine { time: string; ok: boolean; text: string }

export function Composer({ selected, onClose }: { selected: Packet | null; onClose: () => void }) {
  useSignals();
  const [settings, setSettings] = useState<Settings>(() => loadJson(SETTINGS_KEY, { direction: 'rx', fix: true, protocol: 'Game' }));
  const update = (patch: Partial<Settings>) => setSettings(s => { const n = { ...s, ...patch }; saveJson(SETTINGS_KEY, n); return n; });
  const [frameHex, setFrameHex] = useState('');
  const [query, setQuery] = useState('');
  const [entryKey, setEntryKey] = useState('');
  const [values, setValues] = useState<Record<string, string>>({});
  const [record, setRecord] = useState(() => defaultRecord(settings.protocol, settings.direction));
  const [target, setTarget] = useState(0);
  const [keyIndex, setKeyIndex] = useState(-1);
  const [repeat, setRepeat] = useState(1);
  const [interval, setIntervalMs] = useState(250);
  const [sending, setSending] = useState(false);
  const [log, setLog] = useState<LogLine[]>([]);
  const addLog = (ok: boolean, text: string) => setLog(l => [{ time: new Date().toLocaleTimeString(), ok, text }, ...l].slice(0, 30));

  const frame = useMemo(() => { try { return frameHex.trim() ? parseHex(frameHex) : null; } catch { return null; } }, [frameHex]);
  const hexError = frameHex.trim() && !frame ? 'Not hex: an odd number of digits, or a character that is not a hex digit.' : '';
  const sendable = useMemo(() => (frame && frame.length >= 14 ? (settings.fix ? fixFrame(frame.slice()) : frame) : null), [frame, settings.fix]);
  const preview = useMemo(() => (sendable ? dissectFrame(sendable) : null), [sendable]);
  const template = frame ? locatePayload(frame) : null;

  const entries = useMemo(() => {
    const q = query.trim().toLowerCase().replace(/^0x/, '');
    return messageCatalog().filter(e => e.protocol === settings.protocol && (!q || e.name.toLowerCase().includes(q) || hex2(e.id).toLowerCase() === q));
  }, [settings.protocol, query]);
  const entry = messageCatalog().find(e => keyOf(e) === entryKey) ?? null;
  const keys = sessionKeys();
  const connected = targetStatus().state === 'connected';

  const setDirection = (direction: 'rx' | 'tx') => { update({ direction }); setRecord(defaultRecord(settings.protocol, direction)); };
  const setProtocol = (protocol: Protocol) => { update({ protocol }); setEntryKey(''); setValues({}); setRecord(defaultRecord(protocol, settings.direction)); };

  const loadSelected = () => {
    if (!selected) { return; }
    setFrameHex(toHex(selected.data));
    setDirection(selected.direction);
  };

  const putInFrame = () => {
    if (!entry || !frame) { return; }
    try {
      const message = encodeMessage(entry, values);
      const key = keyIndex >= 0 ? parseKey(keys[keyIndex]?.hex ?? '') ?? undefined : undefined;
      const payload = entry.protocol === 'SCERT'
        ? wrapScert(entry.id, message, 0, key)
        : wrapScert(record, message, [0x03, 0x04].includes(record) ? target : 0, key);
      setFrameHex(toHex(replacePayload(frame, payload)));
      addLog(true, `Built ${entry.name} (${payload.length} bytes${key ? ', encrypted' : ''}) into the frame.`);
    } catch (err) {
      addLog(false, (err as Error).message);
    }
  };

  const send = async () => {
    if (!sendable || sending) { return; }
    setSending(true);
    try {
      for (let i = 0; i < repeat; i++) {
        if (i > 0 && interval > 0) { await new Promise(r => setTimeout(r, interval)); }
        const ok = await inject(sendable, settings.direction);
        const what = settings.direction === 'rx' ? 'Injected to the PS2' : 'Sent from the PS2';
        addLog(ok, `${repeat > 1 ? `[${i + 1}/${repeat}] ` : ''}${ok ? what : 'The adapter refused the frame (no adapter, or its queue is full)'}: ${sendable.length} bytes.`);
        if (!ok) { break; }
      }
    } catch (err) {
      addLog(false, (err as Error).message);
    } finally {
      setSending(false);
    }
  };

  return (
    <div className="pv-composer">
      <div className="pv-composer-head">
        <span className="pv-composer-title">Composer</span>
        <span className="muted">{frame ? `${frame.length} bytes` : ''}</span>
        <span className="spacer" />
        <button className="button secondary" disabled={!selected} title="Copy the selected packet into the composer" onClick={loadSelected}>Load selected</button>
        <button className="action" title="Close the composer" onClick={onClose}><Codicon name="close" /></button>
      </div>
      <div className="pv-composer-body">
        <div className="pv-composer-row">
          <div className="pv-seg" role="group" aria-label="Direction">
            <button className={settings.direction === 'rx' ? 'on' : ''} title="The frame arrives at the PS2, as if a server sent it" onClick={() => setDirection('rx')}>To PS2</button>
            <button className={settings.direction === 'tx' ? 'on' : ''} title="The frame leaves through the adapter, as if the PS2 sent it" onClick={() => setDirection('tx')}>From PS2</button>
          </div>
          <label className="pv-check" title="Recompute the IPv4 length and checksum and the TCP/UDP length and checksum before sending">
            <input type="checkbox" checked={settings.fix} onChange={e => update({ fix: e.target.checked })} /> Fix checksums
          </label>
        </div>

        <div className="pv-label">Frame (hex)</div>
        <textarea className={`input pv-frame-input${hexError ? ' invalid' : ''}`} spellCheck={false} value={frameHex}
          placeholder="Select a packet and Load selected, or paste an Ethernet frame as hex" onChange={e => setFrameHex(e.target.value)} />
        {hexError && <div className="pv-note error">{hexError}</div>}
        {preview && (
          <div className="pv-preview">
            <div><span className="cd-badge">{preview.summary.protocol}</span> {preview.summary.server && <span className="cd-badge">{preview.summary.server}</span>} {preview.summary.info}</div>
            <div className="pv-preview-layers">{preview.layers.map((l, i) => <span key={i} className="pv-chip" style={{ borderColor: l.color }}>{l.label}</span>)}</div>
          </div>
        )}
        {frame && frame.length >= 34 && frame[23] === 6 && (
          <div className="pv-note">TCP: the frame goes out with its own sequence numbers; a stack that already saw them drops it as a duplicate.</div>
        )}

        <details className="pv-builder" open>
          <summary>Build a message <span className="muted">{messageCatalog().length} messages</span></summary>
          <div className="pv-composer-row">
            <select className="select" value={settings.protocol} onChange={e => setProtocol(e.target.value as Protocol)}>
              {PROTOCOLS.map(p => <option key={p} value={p}>{p}</option>)}
            </select>
            <input className="input pv-grow" type="search" placeholder="Search messages" value={query} onChange={e => setQuery(e.target.value)} />
          </div>
          <select className="select pv-message-list" size={7} value={entryKey} onChange={e => { setEntryKey(e.target.value); setValues({}); }}>
            {entries.map(e => <option key={keyOf(e)} value={keyOf(e)}>0x{hex2(e.id)}  {e.name}</option>)}
          </select>
          {entry && (
            <>
              {entry.description && <div className="pv-note">{entry.description}</div>}
              <div className="pv-form">
                {entry.fields.map(f => (
                  <label key={f.name} className="pv-form-row" title={hint(f)}>
                    <span>{f.name}</span>
                    {f.options?.length ? (
                      <select className="select" value={values[f.name] ?? ''} onChange={e => setValues(v => ({ ...v, [f.name]: e.target.value }))}>
                        <option value="">0</option>
                        {f.options.map(o => <option key={o} value={o}>{o}</option>)}
                      </select>
                    ) : (
                      <input className="input" placeholder={hint(f)} value={values[f.name] ?? ''} onChange={e => setValues(v => ({ ...v, [f.name]: e.target.value }))} />
                    )}
                  </label>
                ))}
                <label className="pv-form-row" title="Bytes after the fields, as hex">
                  <span>Payload</span>
                  <input className="input" placeholder="hex, after the fields" value={values.Payload ?? ''} onChange={e => setValues(v => ({ ...v, Payload: e.target.value }))} />
                </label>
              </div>
              {entry.protocol !== 'SCERT' && (
                <div className="pv-composer-row">
                  <span className="pv-label">Record</span>
                  <select className="select pv-grow" value={record} onChange={e => setRecord(Number(e.target.value))}>
                    {APP_RECORDS.map(r => <option key={r.id} value={r.id}>{r.name}</option>)}
                  </select>
                  {[0x03, 0x04].includes(record) && (
                    <input className="input pv-tiny" type="number" min={0} title="The player index APP_SINGLE / APP_LIST goes to (from the server: the sender's)"
                      value={target} onChange={e => setTarget(Math.max(0, Math.floor(Number(e.target.value)) || 0))} />
                  )}
                </div>
              )}
              <div className="pv-composer-row">
                <span className="pv-label">Encrypt</span>
                <select className="select pv-grow" value={keyIndex} onChange={e => setKeyIndex(Number(e.target.value))}
                  title="Encrypt the record with a session key, as the game does once keys are exchanged">
                  <option value={-1}>No (plaintext)</option>
                  {keys.map((k, i) => <option key={i} value={i} disabled={!parseKey(k.hex)}>{k.name || `Key ${i + 1}`}</option>)}
                </select>
              </div>
              <div className="pv-composer-row">
                <button className="button" disabled={!template} onClick={putInFrame}
                  title={template ? 'Encode the message and make it the frame\'s TCP/UDP payload' : 'Load a TCP or UDP packet first: its headers are the template'}>Put in frame</button>
                <span className="muted">Replaces the frame's payload with one SCERT record.</span>
              </div>
            </>
          )}
        </details>
      </div>
      <div className="pv-composer-foot">
        <span className="muted">×</span>
        <input className="input pv-tiny" type="number" min={1} max={1000} title="How many times to send" value={repeat}
          onChange={e => setRepeat(Math.min(1000, Math.max(1, Math.floor(Number(e.target.value)) || 1)))} />
        <span className="muted">every</span>
        <input className="input pv-tiny" type="number" min={0} max={60000} step={50} title="Milliseconds between sends" value={interval}
          onChange={e => setIntervalMs(Math.min(60000, Math.max(0, Math.floor(Number(e.target.value)) || 0)))} />
        <span className="muted">ms</span>
        <span className="spacer" />
        <button className="button" disabled={!sendable || sending || !connected} title={connected ? '' : 'Connect to Ps2Emulator first'} onClick={() => void send()}>
          <Codicon name="send" /> {sending ? 'Sending…' : settings.direction === 'rx' ? 'Inject to PS2' : 'Send from PS2'}
        </button>
      </div>
      {log.length > 0 && (
        <div className="pv-log">
          {log.map((l, i) => <div key={i} className={l.ok ? '' : 'error'}><span className="muted">{l.time}</span> {l.text}</div>)}
        </div>
      )}
    </div>
  );
}
