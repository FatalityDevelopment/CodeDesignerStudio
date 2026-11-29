// Convert Cheat Codes: paste a code list, pick (or let it detect) its format and the one wanted; the console packs
// bring the formats (the PS2 pack: raw and CodeBreaker v1 and v7). Titles and descriptions are kept.

import { useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { registerCommand } from '../../platform/commands';
import { cheatFormats, convertCheats, detectCheatFormat } from '../../platform/cheats';
import { consoleInfo } from '../../platform/consoles';
import { registerEditorType } from '../../platform/contributions';
import { info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { description } from '../console/consoleService';
import { activeWorkspace } from '../console/consoleWorkspace';
import { fireActivation } from '../packs/packService';

const CONVERTER = 'cheats.converter';
const AUTO = '';

interface Remembered { console?: string; from?: string; to?: string; text?: string }
const remembered = loadJson<Remembered>('cheatConverter', {});

function Converter() {
  const all = cheatFormats();
  const consoleIds = [...new Set(all.map(f => f.console))];
  const preferred = description()?.system.id ?? activeWorkspace()?.workspace.console;
  const [consoleId, setConsoleId] = useState(remembered.console ?? preferred ?? '');
  const current = consoleIds.includes(consoleId) ? consoleId : (consoleIds.includes(preferred ?? '') ? preferred! : consoleIds[0] ?? '');
  const formats = cheatFormats(current);
  const [fromId, setFromId] = useState(remembered.from ?? AUTO);
  const [toId, setToId] = useState(remembered.to ?? '');
  const [text, setText] = useState(remembered.text ?? '');

  const detected = useMemo(() => (text.trim() ? detectCheatFormat(text, current) : undefined), [text, current, formats.length]);
  const from = fromId === AUTO ? detected : formats.find(f => f.id === fromId);
  const to = formats.find(f => f.id === toId) ?? formats.find(f => f.raw) ?? formats[0];
  const result = useMemo(() => {
    if (!text.trim() || !from || !to) { return { output: '' }; }
    try { return { output: convertCheats(text, from, to) }; } catch (err) { return { error: (err as Error).message }; }
  }, [text, from, to]);

  const remember = (next: Partial<Remembered>) => saveJson('cheatConverter', { console: current, from: fromId, to: to?.id, text, ...next });

  if (!all.length) {
    return (
      <div className="accounts"><div className="accounts-inner">
        <h1>Convert Cheat Codes</h1>
        <p className="muted">No console pack with cheat formats is enabled (the PS2 pack brings CodeBreaker's). Enable one in the Consoles view.</p>
      </div></div>
    );
  }
  return (
    <div className="accounts cheats">
      <div className="accounts-inner wide">
        <div className="mcp-title">
          <h1>Convert Cheat Codes</h1>
          <span className="spacer" />
          <select className="select" value={current} aria-label="Console" onChange={e => { setConsoleId(e.target.value); setFromId(AUTO); setToId(''); remember({ console: e.target.value, from: AUTO, to: '' }); }}>
            {consoleIds.map(id => <option key={id} value={id}>{consoleInfo(id)?.name ?? id}</option>)}
          </select>
        </div>
        <div className="cheats-panes">
          <div className="cheats-pane">
            <div className="cheats-bar">
              <label>From</label>
              <select className="select" value={fromId} onChange={e => { setFromId(e.target.value); remember({ from: e.target.value }); }}>
                <option value={AUTO}>Auto-detect{fromId === AUTO && detected ? `: ${detected.name}` : ''}</option>
                {formats.map(f => <option key={f.id} value={f.id}>{f.name}</option>)}
              </select>
            </div>
            <textarea className="input cheats-text" spellCheck={false} value={text} placeholder={'"Game title"\nInfinite health\n2096F5B8 000000BE'}
              onChange={e => { setText(e.target.value); remember({ text: e.target.value }); }} />
          </div>
          <button className="action cheats-swap" title="Swap: convert the result back" disabled={!result.output || !from}
            onClick={() => { const out = result.output ?? ''; setText(out); setFromId(to?.id ?? AUTO); setToId(from?.id ?? ''); remember({ text: out, from: to?.id, to: from?.id }); }}>
            <Codicon name="arrow-swap" />
          </button>
          <div className="cheats-pane">
            <div className="cheats-bar">
              <label>To</label>
              <select className="select" value={to?.id ?? ''} onChange={e => { setToId(e.target.value); remember({ to: e.target.value }); }}>
                {formats.map(f => <option key={f.id} value={f.id}>{f.name}</option>)}
              </select>
              <span className="spacer" />
              <button className="button secondary" disabled={!result.output} onClick={() => { void navigator.clipboard.writeText(result.output ?? ''); info('Copied.'); }}>
                <Codicon name="copy" /> Copy
              </button>
            </div>
            <textarea className="input cheats-text" readOnly spellCheck={false} value={result.output ?? ''} />
          </div>
        </div>
        {result.error && <div className="chat-notice error"><Codicon name="error" /><span>{result.error}</span></div>}
        {text.trim() && !from && <p className="muted">The format was not recognised: choose it under From.</p>}
        {from?.description && <p className="muted">{from.name}: {from.description}</p>}
        {to?.description && to !== from && <p className="muted">{to.name}: {to.description}</p>}
      </div>
    </div>
  );
}

export function activateCheats(): void {
  registerEditorType({ typeId: CONVERTER, render: () => <Converter /> });
  registerCommand({
    id: 'cheats.convert', title: 'Convert Cheat Codes', category: 'Cheats', icon: 'arrow-swap',
    run: () => {
      // Packs with cheat formats load now, if they have not yet.
      fireActivation('onCheatFormats');
      editors.openEditor({ typeId: CONVERTER, resource: 'cheats-converter', title: 'Convert Cheat Codes', icon: 'arrow-swap' });
    },
  });
}
