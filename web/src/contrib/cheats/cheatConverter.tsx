// Convert Cheat Codes: paste a code list, pick (or let it detect) its format and the one wanted; the console packs
// bring the formats (the PS2 pack: every device omniconvert knows). Titles and descriptions are kept.

import { useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { executeCommand, registerCommand } from '../../platform/commands';
import { cheatFormats, cheatOptions, convertCheats, detectCheatFormat, type CheatOption, type CheatOptionValues } from '../../platform/cheats';
import { consoleInfo } from '../../platform/consoles';
import { registerEditorType } from '../../platform/contributions';
import { info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { description } from '../console/consoleService';
import { activeWorkspace } from '../console/consoleWorkspace';
import { fireActivation } from '../packs/packService';

const CONVERTER = 'cheats.converter';
const AUTO = '';

interface Remembered { console?: string; from?: string; to?: string; text?: string; options?: CheatOptionValues }
const remembered = loadJson<Remembered>('cheatConverter', {});

/** One format option: a hex field, a number, a choice or a checkbox. */
function OptionField({ option: o, value, onChange }: { option: CheatOption; value: number | boolean; onChange: (v: number | boolean) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  if (o.kind === 'boolean') {
    return <label className="cheats-option" title={o.help}><input type="checkbox" checked={!!value} onChange={e => onChange(e.target.checked)} /> {o.label}</label>;
  }
  if (o.kind === 'select') {
    return (
      <label className="cheats-option" title={o.help}>{o.label}
        <select className="select" value={Number(value)} onChange={e => onChange(Number(e.target.value))}>
          {o.choices?.map(c => <option key={c.value} value={c.value}>{c.label}</option>)}
        </select>
      </label>
    );
  }
  const shown = draft ?? (o.kind === 'hex' ? Number(value).toString(16).toUpperCase().padStart(4, '0') : String(value));
  const parse = (t: string) => (o.kind === 'hex' ? (/^[0-9a-f]{1,8}$/i.test(t.trim()) ? parseInt(t, 16) : NaN) : Number(t));
  return (
    <label className="cheats-option" title={o.help}>{o.label}
      <input className={`input${Number.isNaN(parse(shown)) ? ' invalid' : ''}`} value={shown} spellCheck={false} size={o.kind === 'hex' ? 9 : 6}
        onChange={e => { setDraft(e.target.value); const v = parse(e.target.value); if (!Number.isNaN(v)) { onChange(v); } }}
        onBlur={() => setDraft(null)} />
    </label>
  );
}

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
  const [values, setValues] = useState<CheatOptionValues>(remembered.options ?? {});

  const detected = useMemo(() => (text.trim() ? detectCheatFormat(text, current) : undefined), [text, current, formats.length]);
  const from = fromId === AUTO ? detected : formats.find(f => f.id === fromId);
  const to = formats.find(f => f.id === toId) ?? formats.find(f => f.raw) ?? formats[0];
  const result = useMemo(() => {
    if (!text.trim() || !from || !to) { return { output: '' }; }
    try { return { output: convertCheats(text, from, to, values) }; } catch (err) { return { error: (err as Error).message }; }
  }, [text, from, to, values]);

  const remember = (next: Partial<Remembered>) => saveJson('cheatConverter', { console: current, from: fromId, to: to?.id, text, options: values, ...next });
  const setOption = (id: string, value: number | boolean) => {
    const next = { ...values, [id]: value };
    setValues(next);
    remember({ options: next });
  };
  const options = cheatOptions(from, to);

  if (!all.length) {
    return (
      <div className="accounts"><div className="accounts-inner">
        <h1>Convert Cheat Codes</h1>
        <p className="muted">No console pack with cheat formats is enabled (the PS2 pack brings Action Replay, CodeBreaker and GameShark's). Enable one in the Consoles view.</p>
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
        {options.length > 0 && (
          <div className="cheats-options">
            {options.map(o => <OptionField key={o.id} option={o} value={values[o.id] ?? o.default} onChange={v => setOption(o.id, v)} />)}
          </div>
        )}
        <div className="cheats-panes">
          <div className="cheats-pane">
            <div className="cheats-bar">
              <label>From</label>
              <button className="action" title="Clear" disabled={!text} onClick={() => { setText(''); remember({ text: '' }); }}><Codicon name="clear-all" /></button>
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
              <button className="button secondary" disabled={!result.output} title="Open the result in a new editor tab" onClick={() => void executeCommand('workbench.action.files.newUntitledFile', result.output ?? '')}>
                <Codicon name="go-to-file" /> Open in Editor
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
    id: 'cheats.convert', title: 'Code Converter (Convert Cheat Codes)', category: 'Cheats', icon: 'arrow-swap',
    run: () => {
      // Packs with cheat formats load now, if they have not yet.
      fireActivation('onCheatFormats');
      editors.openEditor({ typeId: CONVERTER, resource: 'cheats-converter', title: 'Code Converter', icon: 'arrow-swap' });
    },
  });
}
