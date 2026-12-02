// The Code Porter, as Code Designer's Cheat Porter: moves raw cheat codes from one version of a game to another
// (NTSC to PAL, a demo to the release, one revision to the next). Each side is EE RAM at the same moment in the game:
// a saved snapshot (Snapshot Manager), a dump file, or the emulator's memory now. Port finds every address the codes
// use again in the target (contrib/cheats/cheatPorter.ts, in a worker) and shows each line ported, how sure it is,
// how it was found and, when more than one place fits, the others to choose from.

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { showFileDialog } from '../../platform/fileDialog';
import { basename, fs, joinPath } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { parseCheatBlocks, portedText, type CheatBlock, type PortResult } from '../cheats/cheatPorter';
import { fromBase64 } from './cdp';
import { addCheats, cheatLists } from './cheatLists';
import { showCheatManager } from './cheatManager';
import { cdp, description, status } from './consoleService';
import { listAllSnapshots, type SavedSnapshot } from './snapshotStore';

export const CODE_PORTER = 'console.codePorter';

export function showCodePorter(): void {
  editors.openEditor({ typeId: CODE_PORTER, resource: 'console-code-porter', title: 'Code Porter', icon: 'repo-forked' });
}

/** Where one side's EE RAM comes from. */
type Side = { kind: 'snapshot'; dir: string } | { kind: 'file'; path: string } | { kind: 'now' } | { kind: 'none' };

const EE_RAM = 32 << 20;
const CHUNK = 8 << 20;

async function readSide(side: Side, snapshots: SavedSnapshot[]): Promise<Uint8Array> {
  if (side.kind === 'file') { return (await fs.read(side.path)).bytes; }
  if (side.kind === 'snapshot') {
    const s = snapshots.find(x => x.dir === side.dir);
    const region = s?.regions.find(r => r.space === 'ee-ram');
    if (!s || !region) { throw new Error('That snapshot holds no EE RAM.'); }
    return (await fs.read(joinPath(s.dir, region.file))).bytes;
  }
  if (side.kind === 'now') {
    const out = new Uint8Array(EE_RAM);
    for (let at = 0; at < EE_RAM; at += CHUNK) {
      const reply = await cdp<{ data: string }>('Memory', 'Read', { range: { space: 'ee-ram', address: at, length: CHUNK }, peek: true });
      out.set(fromBase64(reply.data).subarray(0, CHUNK), at);
    }
    return out;
  }
  throw new Error('Choose both sides.');
}

function sideLabel(side: Side, snapshots: SavedSnapshot[]): string {
  if (side.kind === 'snapshot') { const s = snapshots.find(x => x.dir === side.dir); return s ? `${s.game?.serial ?? ''} ${s.name}`.trim() : 'a snapshot'; }
  if (side.kind === 'file') { return basename(side.path); }
  return side.kind === 'now' ? 'Memory now' : '';
}

function SidePicker({ label, value, snapshots, onChange }: { label: string; value: Side; snapshots: SavedSnapshot[]; onChange: (s: Side) => void }) {
  const connected = status().state === 'connected';
  const key = value.kind === 'snapshot' ? `s:${value.dir}` : value.kind === 'file' ? `f:${value.path}` : value.kind;
  return (
    <div className="porter-side">
      <div className="compat-title">{label}</div>
      <select className="select" value={key} onChange={async e => {
        const v = e.target.value;
        if (v === 'browse') {
          const path = await showFileDialog({ title: `${label}: an EE RAM dump (32 MiB)`, filters: [{ label: 'Memory dumps', extensions: ['bin', 'raw', 'dump'] }], key: 'porter' });
          if (path) { onChange({ kind: 'file', path }); }
          return;
        }
        if (v === 'now') { onChange({ kind: 'now' }); }
        else if (v.startsWith('s:')) { onChange({ kind: 'snapshot', dir: v.slice(2) }); }
        else if (v === 'none') { onChange({ kind: 'none' }); }
      }}>
        <option value="none">Choose…</option>
        {connected && <option value="now">Memory now (the running game)</option>}
        {snapshots.filter(s => s.regions.some(r => r.space === 'ee-ram')).map(s => (
          <option key={s.dir} value={`s:${s.dir}`}>{s.game?.serial ? `${s.game.serial} · ` : ''}{s.name} · {new Date(s.taken).toLocaleString()}</option>
        ))}
        {value.kind === 'file' && <option value={key}>{basename(value.path)}</option>}
        <option value="browse">Dump file…</option>
      </select>
      <div className="muted porter-side-note">{value.kind === 'none' ? 'EE RAM of this version, at the same moment as the other.' : sideLabel(value, snapshots)}</div>
    </div>
  );
}

interface Saved { codes?: string }

function CodePorter() {
  const d = description();
  const [snapshots, setSnapshots] = useState<SavedSnapshot[]>([]);
  const [source, setSource] = useState<Side>({ kind: 'none' });
  const [target, setTarget] = useState<Side>(status().state === 'connected' ? { kind: 'now' } : { kind: 'none' });
  const [codes, setCodes] = useState(() => loadJson<Saved>('codePorter', {}).codes ?? '');
  const [busy, setBusy] = useState('');
  const [result, setResult] = useState<{ blocks: CheatBlock[]; port: PortResult } | null>(null);
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const [showLog, setShowLog] = useState(false);
  const worker = useRef<Worker | null>(null);

  useEffect(() => { void listAllSnapshots().then(setSnapshots).catch(() => setSnapshots([])); }, []);
  useEffect(() => () => worker.current?.terminate(), []);

  const blocks = useMemo(() => parseCheatBlocks(codes), [codes]);

  const port = async () => {
    if (!blocks.length) { showError('Paste raw codes to port (a name line, then its codes).'); return; }
    setBusy('Reading memory…');
    setResult(null);
    setChosen({});
    try {
      const [a, b] = await Promise.all([readSide(source, snapshots), readSide(target, snapshots)]);
      setBusy('Porting…');
      worker.current?.terminate();
      const w = new Worker(new URL('../cheats/cheatPorterWorker.ts', import.meta.url), { type: 'module' });
      worker.current = w;
      const done = await new Promise<PortResult>((resolve, reject) => {
        w.onmessage = (e: MessageEvent<{ type: string; done?: number; total?: number; result?: PortResult; message?: string }>) => {
          if (e.data.type === 'progress') { setBusy(`Porting: address ${e.data.done} of ${e.data.total}…`); }
          else if (e.data.type === 'done') { resolve(e.data.result!); }
          else { reject(new Error(e.data.message)); }
        };
        w.onerror = ev => reject(new Error(ev.message));
        const sa = a.slice().buffer;
        const sb = b.slice().buffer;
        w.postMessage({ source: sa, target: sb, blocks }, [sa, sb]);
      });
      w.terminate();
      worker.current = null;
      setResult({ blocks, port: done });
    } catch (err) { showError(`Port: ${(err as Error).message}`); }
    finally { setBusy(''); }
  };

  // The output with any alternative chosen for an ambiguous line.
  const lines = result?.port.lines.map(l => {
    const pick = chosen[`${l.block}:${l.line}`];
    return pick ? { ...l, ported: pick } : l;
  }) ?? [];
  const output = result ? portedText(result.blocks, lines) : '';
  const found = lines.filter(l => l.found).length;

  const fromList = () => {
    const raw = cheatLists().flatMap(l => l.list.cheats).map(c => `${c.name}\n${c.source}`).join('\n\n');
    if (!raw.trim()) { info('The running game has no cheat list to take codes from.'); return; }
    setCodes(raw);
    saveJson('codePorter', { codes: raw });
  };
  const addToList = () => {
    addCheats(result!.blocks.map((b, i) => ({
      name: b.name || `Ported ${i + 1}`, enabled: false,
      source: lines.filter(l => l.block === i).map(l => l.ported ?? `// ${l.original} not found`).join('\n'),
    })));
    info('Added the ported codes to the cheat list (off until you turn them on).');
    showCheatManager();
  };

  return (
    <div className="porter">
      <div className="porter-header">
        <h1>Code Porter</h1>
        <span className="muted">Moves raw codes from one version of a game to another, by finding each address again in the other version's memory.</span>
      </div>
      <div className="porter-sides">
        <SidePicker label="From (the version the codes are for)" value={source} snapshots={snapshots} onChange={setSource} />
        <Codicon name="arrow-right" />
        <SidePicker label="To (the version to port them to)" value={target} snapshots={snapshots} onChange={setTarget} />
      </div>
      <div className="porter-body">
        <div className="porter-codes">
          <div className="cd-toolbar">
            <span className="compat-title">Codes</span>
            <span className="spacer" />
            <span className="muted">{blocks.length} block{blocks.length === 1 ? '' : 's'}, {blocks.reduce((n, b) => n + b.lines.length, 0)} lines</span>
            {d && <button className="cd-tool" title="The running game's cheat lists" onClick={fromList}><Codicon name="sparkle" /><span>From Cheat List</span></button>}
            <button className="cd-tool" disabled={!codes} onClick={() => { setCodes(''); saveJson('codePorter', { codes: '' }); }}><Codicon name="clear-all" /><span>Clear</span></button>
          </div>
          <textarea className="input porter-text" spellCheck={false} value={codes} placeholder={'Infinite Health\n20347A50 000003E7\n\nMax Money\n2034B110 05F5E0FF'}
            onChange={e => { setCodes(e.target.value); saveJson('codePorter', { codes: e.target.value }); }} />
          <div className="account-buttons">
            <button className="button" disabled={!!busy || source.kind === 'none' || target.kind === 'none' || !blocks.length} onClick={() => void port()}>
              <Codicon name="repo-forked" /> Port
            </button>
            {busy && <span className="muted"><Codicon name="loading" className="codicon-modifier-spin" /> {busy}</span>}
          </div>
        </div>
        <div className="porter-results">
          {!result ? (
            <p className="muted porter-hint">
              Take a snapshot in each version at the same place (the same level or menu, with the same things on screen)
              in the Snapshot Manager, choose them as From and To, paste the codes and Port. The memory of a running game
              can be either side.
            </p>
          ) : (
            <>
              <div className="cd-toolbar">
                <span><b>{found}</b> of {lines.length} lines ported</span>
                <span className="spacer" />
                <button className="cd-tool" onClick={() => setShowLog(!showLog)}><Codicon name="output" /><span>{showLog ? 'Results' : 'Log'}</span></button>
                <button className="cd-tool" onClick={() => void navigator.clipboard.writeText(output).then(() => info('Copied.'))}><Codicon name="copy" /><span>Copy</span></button>
                <button className="cd-tool active" disabled={!d} title={d ? 'Into the running game\'s cheat list' : 'Start the game first'} onClick={addToList}><Codicon name="add" /><span>Add to Cheat List</span></button>
              </div>
              {showLog ? <pre className="porter-log">{result.port.log.join('\n')}</pre> : (
                <table className="cd-table porter-table">
                  <thead><tr><th>Code</th><th>Ported</th><th className="num">Sure</th><th>How</th></tr></thead>
                  <tbody>
                    {lines.map((l, i) => {
                      const first = i === 0 || lines[i - 1].block !== l.block;
                      const key = `${l.block}:${l.line}`;
                      return [
                        first ? <tr key={`n${key}`} className="porter-block"><td colSpan={4}>{l.name || 'Codes'}</td></tr> : null,
                        <tr key={key} className={!l.found ? 'porter-missing' : l.confidence < 100 ? 'porter-unsure' : ''}>
                          <td className="cd-table-address">{l.original}</td>
                          <td className="cd-table-address">
                            {l.found ? (l.candidates?.length ? (
                              <select className="select" value={chosen[key] ?? l.ported} onChange={e => setChosen({ ...chosen, [key]: e.target.value })}>
                                {[...new Set([l.ported!, ...l.candidates])].map(c => <option key={c} value={c}>{c}</option>)}
                              </select>
                            ) : l.ported) : <span className="muted">not found</span>}
                          </td>
                          <td className="num"><span className="porter-sure" style={{ ['--sure' as string]: `${l.confidence}%` }}>{l.found ? `${l.confidence}%` : ''}</span></td>
                          <td className="muted" title={l.note}>{l.method}{l.note ? ` · ${l.note}` : ''}</td>
                        </tr>,
                      ];
                    })}
                  </tbody>
                </table>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}

export function renderCodePorter() {
  return <CodePorter />;
}
