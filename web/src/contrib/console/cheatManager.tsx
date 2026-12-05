// The Cheat Manager, as Code Designer's Cheat List window: the game's cheat lists; each cheat ticked on or off, with
// its name, section, source (raw codes and Code Designer Script, checked as you type) and notes; Compile, Send (once,
// as memory writes, or to the emulator's cheat engine, where the ticked cheats hold every frame) and Save .bin.

import { useEffect, useMemo, useRef, useState } from 'react';
import type * as Monaco from 'monaco-editor';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { fs } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { editorOptions } from '../files/codeEditor';
import { loadMonaco } from '../files/textFiles';
import { CDS_DIALECTS } from './cdsDialects';
import { consoleOfScript } from './cdsEditor';
import type { CdsResult } from './cdsLanguage';
import {
  activeList, addCheats, cheatGame, cheatLists, compileCheat, createList, deleteList, engineHolds, listCodes, putList, sendOnce,
  sendToEngine,
} from './cheatLists';
import { codesBinary, parsePasted, plural, type Cheat, type CheatList } from './cheatModel';
import { status } from './consoleService';

export const CHEAT_MANAGER = 'console.cheatManager';

/** How Send sends, remembered across sessions. */
const sendMode = signal<'engine' | 'once'>(loadJson<{ mode: 'engine' | 'once' }>('cheatManager.mode', { mode: 'engine' }).mode);

export function showCheatManager(): void {
  editors.openEditor({ typeId: CHEAT_MANAGER, resource: 'console-cheat-manager', title: 'Cheat Manager', icon: 'sparkle' });
}

export function renderCheatManager() {
  return <CheatManager />;
}

/** A cheat's source in a CDS editor (diagnostics, completion), one model per cheat while it is selected. */
function SourceEditor({ id, value, onChange }: { id: string; value: string; onChange: (text: string) => void }) {
  const host = useRef<HTMLDivElement>(null);
  const changed = useRef(onChange);
  changed.current = onChange;
  useEffect(() => {
    let disposed = false;
    let editor: Monaco.editor.IStandaloneCodeEditor | null = null;
    let model: Monaco.editor.ITextModel | null = null;
    void loadMonaco().then(monaco => {
      if (disposed || !host.current) { return; }
      model = monaco.editor.createModel(value, CDS_DIALECTS[consoleOfScript(value)].language, monaco.Uri.parse(`cheat:/${encodeURIComponent(id)}.cds`));
      editor = monaco.editor.create(host.current, {
        ...editorOptions(), model, theme: 'dark-modern', automaticLayout: true, fixedOverflowWidgets: true,
        minimap: { enabled: false }, lineNumbers: 'on', scrollBeyondLastLine: false,
      });
      model.onDidChangeContent(() => changed.current(model!.getValue()));
    });
    return () => { disposed = true; editor?.dispose(); model?.dispose(); };
    // One editor per cheat: `value` seeds it, edits flow out through onChange.
  }, [id]);
  return <div className="cm-source" ref={host} />;
}

type Busy = '' | 'compile' | 'send' | 'save';

function CheatManager() {
  const lists = cheatLists();
  const game = cheatGame();
  const file = activeList();
  const entry = lists.find(l => l.file === file) ?? lists[0];
  const list = entry?.list;
  const connected = status().state === 'connected';
  const mode = sendMode();
  const [selected, setSelected] = useState(0);
  const [filter, setFilter] = useState('');
  const [pasteOpen, setPasteOpen] = useState(false);
  const [pasteText, setPasteText] = useState('');
  const [busy, setBusy] = useState<Busy>('');
  const [results, setResults] = useState<Map<string, CdsResult>>(new Map());
  const [engineOn, setEngineOn] = useState(false);
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);

  const cheats = list?.cheats ?? [];
  const cheat: Cheat | undefined = cheats[selected];
  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return cheats.map((c, index) => ({ c, index }))
      .filter(({ c }) => !q || c.name.toLowerCase().includes(q) || (c.section ?? '').toLowerCase().includes(q) || c.source.toLowerCase().includes(q));
  }, [cheats, filter]);
  const enabled = cheats.filter(c => c.enabled).length;

  useEffect(() => { setSelected(0); setResults(new Map()); }, [entry?.file]);
  useEffect(() => {
    if (!list || !connected) { setEngineOn(false); return; }
    engineHolds(list).then(setEngineOn, () => setEngineOn(false));
  }, [list?.title, connected, busy]);
  // The selected cheat is compiled a moment after it changes, for its codes and its dot.
  useEffect(() => {
    if (!cheat?.source.trim()) { return; }
    const source = cheat.source;
    const timer = setTimeout(() => {
      compileCheat(cheat).then(r => setResults(m => new Map(m).set(source, r)), () => {});
    }, 500);
    return () => clearTimeout(timer);
  }, [cheat?.source]);

  const update = (next: CheatList) => { if (entry) { putList(entry.file, next); } };
  const patch = (index: number, change: Partial<Cheat>) => update({ ...list!, cheats: cheats.map((c, k) => (k === index ? { ...c, ...change } : c)) });
  const say = (text: string, error = false) => setMessage({ text, error });

  const newList = async () => {
    const title = await showInputBox({ title: 'New cheat list', placeholder: 'Its name', value: game && game !== 'unknown' ? `${game} cheats` : 'Cheats' });
    if (title?.trim()) { createList(title.trim()); }
  };
  const renameList = async () => {
    if (!entry) { return; }
    const title = await showInputBox({ title: 'Rename cheat list', value: entry.list.title });
    if (title?.trim()) { update({ ...entry.list, title: title.trim() }); }
  };
  const removeList = async () => {
    if (!entry || !(await confirm(`Delete the cheat list "${entry.list.title}"?`, `Its ${cheats.length} cheats and its file are deleted.`, "Delete"))) { return; }
    await deleteList(entry.file);
  };
  const addCheat = () => {
    addCheats([{ name: 'New cheat', enabled: true, source: '' }], entry?.file);
    setSelected(cheats.length);
  };
  const removeCheat = () => {
    if (!cheat) { return; }
    update({ ...list!, cheats: cheats.filter((_, k) => k !== selected) });
    setSelected(Math.max(0, Math.min(selected, cheats.length - 2)));
  };
  const paste = () => {
    const pasted = parsePasted(pasteText);
    if (!pasted.length) { say('No codes found: put each cheat\'s name (#Name, [Name] or a plain line) above its codes.', true); return; }
    addCheats(pasted, entry?.file);
    setPasteText('');
    setPasteOpen(false);
    say(`Added ${pasted.length} cheat${pasted.length === 1 ? '' : 's'}.`);
  };

  /** Compiles every ticked cheat; reports the first errors. */
  const compileAll = async () => {
    const { codes, failed } = await listCodes(list!);
    const next = new Map(results);
    for (const c of cheats.filter(x => x.enabled && x.source.trim())) {
      next.set(c.source, await compileCheat(c));
    }
    setResults(next);
    if (failed.length) {
      const first = failed[0];
      const d = first.result.diagnostics.find(x => x.severity === 'error');
      say(`${failed.length} cheat${failed.length === 1 ? '' : 's'} did not compile; "${first.cheat.name}" line ${d?.line}: ${d?.message}`, true);
      return null;
    }
    return codes;
  };

  const run = async (what: Busy) => {
    if (!list || busy) { return; }
    setBusy(what);
    setMessage(null);
    try {
      const codes = await compileAll();
      if (!codes) { return; }
      if (what === 'compile') { say(`${enabled} cheat${enabled === 1 ? '' : 's'} on: ${plural(codes.length, 'code')}.`); }
      if (what === 'send' && mode === 'engine') {
        await sendToEngine(list, codes);
        say(codes.length ? `The cheat engine applies ${plural(codes.length, 'code')} every frame.` : 'No cheat is ticked: the engine applies none of this list.');
      }
      if (what === 'send' && mode === 'once') {
        const { bytes, engineOnly } = await sendOnce(codes);
        say(`Wrote ${bytes} bytes${engineOnly ? `; ${engineOnly} codes (conditionals, timers…) only work in the cheat engine` : ''}.`, engineOnly > 0);
      }
      if (what === 'save') {
        const path = await showFileDialog({ title: 'Save the codes as raw pairs', save: true, filters: [{ label: 'Binary', extensions: ['bin'] }], key: 'cheats:bin' });
        if (path) { await fs.write(path, codesBinary(codes), { create: true }); info(`Saved ${codes.length} codes to ${path}.`); }
      }
    } catch (err) {
      say((err as Error).message, true);
      showError(`Cheat Manager: ${(err as Error).message}`);
    } finally {
      setBusy('');
    }
  };

  const setMode = (m: 'engine' | 'once') => { sendMode.set(m); saveJson('cheatManager.mode', { mode: m }); };
  const dot = (c: Cheat) => {
    const r = results.get(c.source);
    if (!r) { return ''; }
    return r.errors ? 'cm-dot-error' : 'cm-dot-ok';
  };
  const result = cheat ? results.get(cheat.source) : undefined;

  return (
    <div className="cm">
      <div className="cd-toolbar">
        <select className="cd-tool" value={entry?.file ?? ''} onChange={e => activeList.set(e.target.value)} aria-label="Cheat list" disabled={!lists.length}>
          {!lists.length && <option value="">No cheat lists</option>}
          {lists.map(l => <option key={l.file} value={l.file}>{l.list.title} ({l.list.cheats.length})</option>)}
        </select>
        <button className="cd-tool" title="New cheat list for this game" onClick={() => void newList()}><Codicon name="new-file" /><span>New List</span></button>
        <button className="cd-tool" title="Rename this list" disabled={!entry} onClick={() => void renameList()}><Codicon name="edit" /></button>
        <button className="cd-tool" title="Delete this list" disabled={!entry} onClick={() => void removeList()}><Codicon name="trash" /></button>
        <span className="cm-sep" />
        <button className="cd-tool" onClick={addCheat}><Codicon name="add" /><span>New Cheat</span></button>
        <button className={`cd-tool${pasteOpen ? ' active' : ''}`} title="Paste codes: one cheat per #Name, [Name] or name line" onClick={() => setPasteOpen(!pasteOpen)}><Codicon name="clippy" /><span>Paste</span></button>
        <span className="cm-sep" />
        <button className="cd-tool" disabled={!list || !!busy} title="Compile the ticked cheats" onClick={() => void run('compile')}><Codicon name="zap" /><span>{busy === 'compile' ? 'Compiling…' : 'Compile'}</span></button>
        <span className="cm-split">
          <button className="cd-tool active" disabled={!list || !!busy || !connected}
            title={mode === 'engine' ? 'Apply the ticked cheats every frame (the emulator\'s cheat engine)' : 'Write the ticked cheats to memory once'}
            onClick={() => void run('send')}>
            <Codicon name="play" /><span>{busy === 'send' ? 'Sending…' : mode === 'engine' ? 'Send to Engine' : 'Send Once'}</span>
          </button>
          <select className="cd-tool" value={mode} onChange={e => setMode(e.target.value as 'engine' | 'once')} title="How to send">
            <option value="engine">Cheat engine (every frame)</option>
            <option value="once">Once (memory write)</option>
          </select>
        </span>
        <button className="cd-tool" disabled={!list || !!busy} title="Save the ticked cheats' codes as raw pairs (.bin)" onClick={() => void run('save')}><Codicon name="save" /><span>Save .bin</span></button>
        <span className="spacer" />
        <span className={`cm-pill${engineOn ? ' on' : ''}`} title={engineOn ? 'The emulator applies this list every frame' : 'The emulator does not apply this list'}>
          <span className="cm-pill-dot" />{engineOn ? 'Engine on' : 'Engine off'}
        </span>
        {!connected && <span className="muted">No emulator</span>}
      </div>

      {pasteOpen && (
        <div className="cd-panel cm-paste">
          <textarea className="input cm-code" spellCheck={false} value={pasteText} onChange={e => setPasteText(e.target.value)}
            placeholder={'#Infinite Health\n20123456 000003E8\n\n[Max Ammo]\n20789ABC 000001F4'} />
          <div className="cm-paste-actions">
            <span className="muted">One cheat per <b>#Name</b>, <b>[Name]</b> or name line above its codes.</span>
            <span className="spacer" />
            <button className="cd-tool" onClick={() => setPasteOpen(false)}>Cancel</button>
            <button className="cd-tool active" disabled={!pasteText.trim()} onClick={paste}>Add</button>
          </div>
        </div>
      )}
      {message && <div className={`cm-status${message.error ? ' error' : ''}`}>{message.text}</div>}

      <div className="cm-body">
        <section className="cm-list">
          <div className="cm-list-head">
            <input type="checkbox" title="Tick or untick all" disabled={!cheats.length}
              checked={cheats.length > 0 && enabled === cheats.length}
              ref={el => { if (el) { el.indeterminate = enabled > 0 && enabled < cheats.length; } }}
              onChange={e => update({ ...list!, cheats: cheats.map(c => ({ ...c, enabled: e.target.checked })) })} />
            <span className="muted">{enabled} / {cheats.length} on</span>
            <input className="input cm-filter" placeholder="Filter…" value={filter} onChange={e => setFilter(e.target.value)} />
          </div>
          <div className="cm-rows">
            {!lists.length && <div className="cm-empty">This game has no cheat lists yet. <button className="link-button" onClick={() => void newList()}>Make one</button>, or paste codes.</div>}
            {list && !cheats.length && <div className="cm-empty">This list is empty: add cheats with New Cheat or Paste.</div>}
            {visible.map(({ c, index }) => (
              <div key={index} className={`cm-row${index === selected ? ' selected' : ''}${c.enabled ? ' on' : ''}`} onClick={() => setSelected(index)}>
                <input type="checkbox" checked={c.enabled} onClick={e => e.stopPropagation()} onChange={e => patch(index, { enabled: e.target.checked })} />
                <span className="cm-row-name" title={(c.section ? `${c.section} › ` : '') + c.name}>
                  {c.section && <span className="muted">{c.section} › </span>}{c.name || 'Untitled'}
                </span>
                <span className="muted">{c.source.split('\n').filter(l => l.trim()).length}</span>
                <span className={`cm-dot ${dot(c)}`} />
              </div>
            ))}
          </div>
        </section>

        <section className="cm-editor">
          {!cheat ? <div className="cm-empty">Select a cheat to edit it.</div> : (
            <>
              <div className="cm-fields">
                <input className="input cm-name" placeholder="Cheat name" spellCheck={false} value={cheat.name} onChange={e => patch(selected, { name: e.target.value })} />
                <input className="input cm-section" placeholder="Section" title="Section (folder) in the list" spellCheck={false} value={cheat.section ?? ''} onChange={e => patch(selected, { section: e.target.value || undefined })} />
                <label className="cm-check"><input type="checkbox" checked={cheat.enabled} onChange={e => patch(selected, { enabled: e.target.checked })} /> On</label>
                <button className="cd-tool" title="Delete this cheat" onClick={removeCheat}><Codicon name="trash" /></button>
              </div>
              <SourceEditor key={`${entry!.file}:${selected}`} id={`${entry!.file}/${selected}`} value={cheat.source} onChange={source => patch(selected, { source })} />
              <input className="input cm-notes" placeholder="Description" value={cheat.notes ?? ''} onChange={e => patch(selected, { notes: e.target.value || undefined })} />
              <div className="cm-output">
                <div className="cm-output-head">
                  <span className="cm-title">Compiled</span>
                  <span className="muted">{result ? plural(result.codes?.length ?? 0, 'code') : cheat.source.trim() ? 'compiling…' : 'no source'}</span>
                  <span className="spacer" />
                  <button className="cd-tool" disabled={!result?.codes?.length} onClick={() => void navigator.clipboard.writeText((result?.codes ?? []).map(c => `${c.code} ${c.value}`).join('\n')).then(() => info('Copied the codes.'))}>
                    <Codicon name="copy" /><span>Copy</span>
                  </button>
                </div>
                {result?.errors
                  ? <ul className="cm-errors">{result.diagnostics.filter(d => d.severity === 'error').map((d, k) => <li key={k}><b>line {d.line}</b> {d.message}</li>)}</ul>
                  : <pre className="cm-codes">{(result?.codes ?? []).map(c => `${c.code} ${c.value}`).join('\n')}</pre>}
              </div>
            </>
          )}
        </section>
      </div>
    </div>
  );
}
