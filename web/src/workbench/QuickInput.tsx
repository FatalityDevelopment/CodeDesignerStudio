// The quick input widget at the top centre: command palette (`>` prefix), quick open (no prefix: open editors and
// what features offer) and pick lists. Typing `>` in quick open switches to commands, as in VS Code.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Codicon } from '../base/Codicon';
import { allCommands, commandLabel, executeCommand, isEnabled, searchCommands } from '../platform/commands';
import { keybindingFor } from '../platform/keybindings';
import { closeQuickInput, matchesQuery, quickInput, quickOpenProviders, type QuickPickItem } from '../platform/quickInput';
import { allTabs } from './editors';
import * as editorService from './editorService';

interface Row extends QuickPickItem {
  id: string;
  run: () => void;
  group?: string;
}

/** Commands run most recently first, as VS Code's "recently used". */
const recent: string[] = [];

function commandRows(query: string): Row[] {
  const found = searchCommands(allCommands(), query);
  if (!query.trim()) {
    found.sort((a, b) => {
      const ra = recent.indexOf(a.id), rb = recent.indexOf(b.id);
      return (ra < 0 ? 1e9 : ra) - (rb < 0 ? 1e9 : rb);
    });
  }
  return found.map(c => ({
    id: c.id,
    label: commandLabel(c),
    keybinding: keybindingFor(c.id),
    disabled: !isEnabled(c),
    group: recent.includes(c.id) && !query.trim() ? 'recently used' : undefined,
    run: () => {
      recent.splice(0, recent.length, c.id, ...recent.filter(r => r !== c.id).slice(0, 9));
      void executeCommand(c.id);
    },
  }));
}

function openRows(query: string): Row[] {
  const tabs = allTabs(editorService.editors()).map(({ group, tab }) => ({
    id: `editor:${group.id}:${tab.key}`,
    label: tab.input.title,
    description: tab.input.description,
    icon: tab.input.icon,
    group: 'open editors',
    run: () => editorService.activateEditor(group.id, tab.key),
  }));
  const offered = quickOpenProviders().flatMap(p => p.items().map((item, i) => ({ ...item, id: `${p.id}:${i}`, group: p.id })));
  return [...tabs, ...offered].filter(r => matchesQuery(`${r.label} ${r.description ?? ''}`, query));
}

export function QuickInput() {
  const request = quickInput();
  const [value, setValue] = useState('');
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);

  // Focus as it opens (in the same frame), so keys typed right after the shortcut land in it.
  useLayoutEffect(() => {
    if (!request) { return; }
    setValue(request.mode === 'commands' ? `>${request.value}` : request.value);
    setActive(0);
    input.current?.focus();
  }, [request]);

  useEffect(() => { list.current?.querySelector('.active')?.scrollIntoView({ block: 'nearest' }); }, [active]);

  if (!request) { return null; }

  const commands = request.mode !== 'pick' && value.startsWith('>');
  const query = commands ? value.slice(1) : value;
  const rows: Row[] = request.mode === 'pick'
    ? (request.items ?? []).map((item, i) => ({ ...item, id: String(i), run: () => closeQuickInput(item) }))
      .filter(r => matchesQuery(`${r.label} ${r.description ?? ''}`, query))
    : commands ? commandRows(query) : openRows(query);
  const placeholder = request.placeholder
    ?? (commands ? 'Type the name of a command to run.' : 'Search open editors and regions (type > for commands)');

  const run = (row: Row | undefined) => {
    if (!row || row.disabled) { return; }
    if (request.mode === 'pick') { row.run(); return; }
    closeQuickInput();
    // After the widget closes, so a command that opens a prompt of its own gets the focus.
    setTimeout(row.run, 0);
  };

  return (
    <div className="quick-input-backdrop" onPointerDown={e => { if (e.target === e.currentTarget) { closeQuickInput(); } }}>
      <div className="quick-input" role="dialog" aria-label="Quick Input">
        <div className="quick-input-box">
          <input ref={input} value={value} placeholder={placeholder} aria-label={placeholder} spellCheck={false}
            onChange={e => { setValue(e.target.value); setActive(0); }}
            onBlur={() => setTimeout(() => { if (!document.activeElement?.closest('.quick-input')) { closeQuickInput(); } }, 0)}
            onKeyDown={e => {
              if (e.key === 'ArrowDown') { e.preventDefault(); setActive(i => Math.min(rows.length - 1, i + 1)); }
              else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(i => Math.max(0, i - 1)); }
              else if (e.key === 'PageDown') { e.preventDefault(); setActive(i => Math.min(rows.length - 1, i + 10)); }
              else if (e.key === 'PageUp') { e.preventDefault(); setActive(i => Math.max(0, i - 10)); }
              else if (e.key === 'Enter') { e.preventDefault(); run(rows[active]); }
              else if (e.key === 'Escape') { e.preventDefault(); closeQuickInput(); }
              e.stopPropagation();
            }} />
        </div>
        <ul className="quick-input-list" role="listbox" ref={list}>
          {rows.map((row, i) => (
            <li key={row.id} role="option" aria-selected={i === active} aria-disabled={row.disabled || undefined}
              className={`quick-input-row${i === active ? ' active' : ''}${row.disabled ? ' disabled' : ''}${row.group && row.group !== rows[i - 1]?.group ? ' group-start' : ''}`}
              onPointerMove={() => setActive(i)} onPointerDown={e => e.preventDefault()} onClick={() => run(row)}>
              {row.icon && <Codicon name={row.icon} />}
              <span className="quick-input-label">{row.label}</span>
              {row.description && <span className="quick-input-description">{row.description}</span>}
              {row.group && row.group !== rows[i - 1]?.group && <span className="quick-input-group">{row.group}</span>}
              {row.keybinding && <span className="quick-input-keybinding">{row.keybinding.split('+').map(k => <kbd key={k}>{k}</kbd>)}</span>}
            </li>
          ))}
          {!rows.length && <li className="quick-input-row empty">{commands ? 'No matching commands' : 'No matching results'}</li>}
        </ul>
      </div>
    </div>
  );
}
