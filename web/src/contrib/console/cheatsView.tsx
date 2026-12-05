// The code entry panel, as Code Designer's Cheats tab: type or paste raw codes or Code Designer Script, Compile (or
// compile the open .cds file instead), Send once or to the cheat engine, or add them to the Cheat Manager's list.

import { useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { FILE_EDITOR, fileState } from '../files/textFiles';
import { compileCds } from './cdsEditor';
import type { CdsResult } from './cdsLanguage';
import { addCheats, compilePlain, engineFormat, scriptFolder, sendOnce, usesCds } from './cheatLists';
import { showCheatManager } from './cheatManager';
import { cdp, status } from './consoleService';
import { joinPath } from '../../platform/fileSystem';
import { codeText, parseCodeText, parsePasted, plural } from './cheatModel';

/** The name codes sent from this panel run under in the cheat engine. */
const PANEL_CHEAT = 'code entry';

export function CheatsView() {
  const [text, setText] = useState(() => loadJson<{ text: string }>('cheatsView', { text: '' }).text);
  const [mode, setMode] = useState<'engine' | 'once'>(() => loadJson<{ mode: 'engine' | 'once' }>('cheatsView.mode', { mode: 'engine' }).mode);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ from: string; r: CdsResult } | null>(null);
  const connected = status().state === 'connected';

  const edit = (value: string) => { setText(value); saveJson('cheatsView', { text: value }); };
  const folder = scriptFolder();

  const compile = async (source: string, path?: string): Promise<CdsResult | null> => {
    try {
      const r = usesCds() || path
        ? await compileCds(source, path ?? (folder ? joinPath(folder, 'entry.cds') : undefined), 'compile')
        : compilePlain(source);
      setResult({ from: path ? path.replace(/^.*[\\/]/, '') : 'codes', r });
      return r;
    } catch (err) {
      showError(`Compile: ${(err as Error).message}`);
      return null;
    }
  };
  const guard = async (fn: () => Promise<void>) => {
    if (busy) { return; }
    setBusy(true);
    try { await fn(); } catch (err) { showError((err as Error).message); } finally { setBusy(false); }
  };

  const compileActiveFile = () => guard(async () => {
    const input = editors.activeInput();
    const state = input?.typeId === FILE_EDITOR && input.resource.toLowerCase().endsWith('.cds') ? fileState(input.resource) : undefined;
    if (state?.status !== 'text') { showError('Open a .cds file to compile it.'); return; }
    await compile(state.file.model.getValue(), input!.resource);
  });

  const send = () => guard(async () => {
    const r = await compile(text);
    if (!r) { return; }
    if (r.errors) { showError('The codes have errors and were not sent.'); return; }
    const codes = (r.codes ?? []).map(parseCodeText);
    if (mode === 'engine') {
      await cdp('Cheats', 'Add', { cheat: { name: PANEL_CHEAT, format: engineFormat().engine, code: codes.map(codeText).join('\n'), enabled: true } });
      info(`The cheat engine applies ${plural(codes.length, 'code')} every frame (as "${PANEL_CHEAT}").`);
    } else {
      const { bytes, engineOnly } = await sendOnce(codes);
      info(`Wrote ${bytes} bytes${engineOnly ? `; ${engineOnly} codes only work in the cheat engine` : ''}.`);
    }
  });

  const stop = () => guard(async () => {
    await cdp('Cheats', 'Remove', { id: PANEL_CHEAT }).catch(() => {});
    info('The cheat engine no longer applies the code entry codes.');
  });

  const addToList = () => {
    const pasted = parsePasted(text);
    const cheats = pasted.length && pasted.reduce((n, c) => n + c.source.split('\n').length, 0) === text.split('\n').filter(l => /^\s*[0-9a-f]{8}\s+[0-9a-f]{8}\s*$/i.test(l)).length
      ? pasted
      : [{ name: 'New cheat', enabled: true, source: text.trim() }];
    addCheats(cheats);
    showCheatManager();
  };

  const diagnostics = result?.r.diagnostics ?? [];
  return (
    <div className="cv">
      <textarea className="input cv-code" spellCheck={false} value={text} onChange={e => edit(e.target.value)}
        onKeyDown={e => { if (e.key === 'Enter' && e.ctrlKey) { e.preventDefault(); void guard(async () => { await compile(text); }); } }}
        placeholder={'#Infinite Health\n20123456 000003E8\n\n#Moon jump (CDS)\nfreeze half $00347A52 = 03E7\naddress $00200000\n  addiu v0, zero, 1'} />
      <div className="cv-actions">
        <button className="cd-tool" disabled={busy || !text.trim()} title="Compile to raw codes (Ctrl+Enter)" onClick={() => void guard(async () => { await compile(text); })}><Codicon name="zap" /><span>Compile</span></button>
        <button className="cd-tool" disabled={busy} title="Compile the open .cds file instead" onClick={() => void compileActiveFile()}><Codicon name="file-code" /></button>
        <button className="cd-tool" disabled={!text.trim()} title="Add these codes to the Cheat Manager's list" onClick={addToList}><Codicon name="add" /></button>
      </div>
      <div className="cv-actions">
        <select className="cd-tool" value={mode} onChange={e => { const m = e.target.value as 'engine' | 'once'; setMode(m); saveJson('cheatsView.mode', { mode: m }); }}>
          <option value="engine">Engine (every frame)</option>
          <option value="once">Once (memory write)</option>
        </select>
        <button className="cd-tool active" disabled={busy || !connected || !text.trim()} onClick={() => void send()}><Codicon name="play" /><span>Send</span></button>
        <button className="cd-tool" disabled={busy || !connected} title="Stop applying the codes sent from here" onClick={() => void stop()}><Codicon name="debug-stop" /></button>
      </div>
      {result && (
        <div className="cv-output">
          <div className="cv-output-head">
            <span className="muted">{result.from}: {plural(result.r.codes?.length ?? 0, 'code')}</span>
            <span className="spacer" />
            <button className="action" title="Use these codes as the source" disabled={!result.r.codes?.length} onClick={() => edit((result.r.codes ?? []).map(c => `${c.code} ${c.value}`).join('\n'))}><Codicon name="arrow-up" /></button>
            <button className="action" title="Copy the codes" disabled={!result.r.codes?.length} onClick={() => void navigator.clipboard.writeText((result.r.codes ?? []).map(c => `${c.code} ${c.value}`).join('\n'))}><Codicon name="copy" /></button>
          </div>
          {diagnostics.length > 0 && (
            <ul className="cm-errors">
              {diagnostics.map((d, k) => <li key={k} className={d.severity}><b>{d.line}:{d.column}</b> {d.message}</li>)}
            </ul>
          )}
          <pre className="cm-codes">{(result.r.codes ?? []).map(c => `${c.code} ${c.value}`).join('\n')}</pre>
        </div>
      )}
    </div>
  );
}
