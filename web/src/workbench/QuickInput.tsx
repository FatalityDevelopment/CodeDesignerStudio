// The quick input widget at the top centre: command palette (`>` prefix), quick open (no prefix: open editors,
// then what features offer, such as the workspace's files), pick lists and typed inputs (file dialogs, input
// boxes). Typing `>` in quick open switches to commands, as in VS Code.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Codicon } from '../base/Codicon';
import { allCommands, commandLabel, executeCommand, isEnabled, searchCommands } from '../platform/commands';
import { keybindingFor } from '../platform/keybindings';
import { closeQuickInput, matchesQuery, quickInput, quickOpenProviders, type QuickPickItem } from '../platform/quickInput';
import { allTabs } from './editors';
import * as editorService from './editorService';

interface Row extends QuickPickItem {
  id: string;
  run?: () => void;
  group?: string;
}

/** Commands run most recently first, as VS Code's "recently used". */
const recent: string[] = [];
const MAX_ROWS = 300;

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

async function openRows(query: string): Promise<Row[]> {
  const tabs: Row[] = allTabs(editorService.editors())
    .filter(({ tab }) => matchesQuery(`${tab.input.title} ${tab.input.description ?? ''}`, query))
    .map(({ group, tab }) => ({
      id: `editor:${group.id}:${tab.key}`,
      label: tab.input.title,
      description: tab.input.description,
      icon: tab.input.icon,
      group: 'open editors',
      run: () => editorService.activateEditor(group.id, tab.key),
    }));
  const offered = await Promise.all(quickOpenProviders().map(async p => (await p.items(query)).map((item, i) => ({ ...item, id: `${p.id}:${i}`, group: p.label }))));
  return [...tabs, ...offered.flat()];
}

export function QuickInput() {
  const request = quickInput();
  const [value, setValue] = useState('');
  const [active, setActive] = useState(0);
  const [rows, setRows] = useState<Row[]>([]);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const busy = useRef(false);

  // Focus as it opens (in the same frame), so keys typed right after the shortcut land in it.
  useLayoutEffect(() => {
    if (!request) { return; }
    setValue(request.mode === 'commands' ? `>${request.value}` : request.value);
    setActive(0);
    input.current?.focus();
  }, [request]);

  const commands = request?.mode !== 'pick' && value.startsWith('>');
  const query = commands ? value.slice(1) : value;
  const asynchronous = !!request && (request.mode === 'open' ? !commands : !!request.provide);

  // Commands and fixed lists are computed as the value changes (Enter right after typing sees them); file
  // searches and folder listings answer later, the newest request winning.
  const syncRows: Row[] | null = !request || asynchronous ? null
    : commands ? commandRows(query)
    : (request.items ?? []).map((item, i) => ({ ...item, id: String(i) })).filter(r => matchesQuery(`${r.label} ${r.description ?? ''}`, value));
  useEffect(() => {
    if (!request || !asynchronous) { return; }
    let current = true;
    const set = (next: Row[]) => { if (current) { setRows(next.slice(0, MAX_ROWS)); setActive(a => Math.min(a, Math.max(0, next.length - 1))); } };
    if (request.mode === 'pick' && request.provide) {
      void Promise.resolve(request.provide(value)).then(items => set(items.map((item, i) => ({ ...item, id: `${i}:${item.label}` }))));
    } else {
      void openRows(query).then(set);
    }
    return () => { current = false; };
  }, [request, value, asynchronous, query]);
  const shown = (syncRows ?? rows).slice(0, MAX_ROWS);

  useEffect(() => { list.current?.querySelector('.active')?.scrollIntoView({ block: 'nearest' }); }, [active]);

  if (!request) { return null; }

  const placeholder = request.placeholder
    ?? (commands ? 'Type the name of a command to run.' : 'Search files by name (type > for commands)');

  const accept = async (index = active) => {
    const row = shown[index];
    if (request.accept) {
      if (busy.current) { return; }
      busy.current = true;
      try {
        const next = await request.accept(value, row?.disabled ? undefined : row);
        if (typeof next === 'string') { setValue(next); setActive(0); input.current?.focus(); return; }
        closeQuickInput();
      } finally {
        busy.current = false;
      }
      return;
    }
    if (!row || row.disabled) { return; }
    if (request.mode === 'pick') { closeQuickInput(row); return; }
    closeQuickInput();
    // After the widget closes, so a command that opens a prompt of its own gets the focus.
    setTimeout(() => row.run?.(), 0);
  };

  return (
    <div className="quick-input-backdrop" onPointerDown={e => { if (e.target === e.currentTarget) { closeQuickInput(); } }}>
      <div className="quick-input" role="dialog" aria-label={request.title ?? 'Quick Input'}>
        {request.title && <div className="quick-input-title">{request.title}</div>}
        <div className="quick-input-box">
          <input ref={input} value={value} placeholder={placeholder} aria-label={placeholder} spellCheck={false}
            onChange={e => { setValue(e.target.value); setActive(0); }}
            onBlur={() => setTimeout(() => { if (!document.activeElement?.closest('.quick-input, .dialog-box')) { closeQuickInput(); } }, 0)}
            onKeyDown={e => {
              if (e.key === 'ArrowDown') { e.preventDefault(); setActive(i => Math.min(shown.length - 1, i + 1)); }
              else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(i => Math.max(0, i - 1)); }
              else if (e.key === 'PageDown') { e.preventDefault(); setActive(i => Math.min(shown.length - 1, i + 10)); }
              else if (e.key === 'PageUp') { e.preventDefault(); setActive(i => Math.max(0, i - 10)); }
              else if (e.key === 'Enter') { e.preventDefault(); void accept(); }
              else if (e.key === 'Escape') { e.preventDefault(); closeQuickInput(); }
              else if (e.key === 'Tab' && request.complete && shown[active]) {
                e.preventDefault();
                const next = request.complete(shown[active]);
                if (next) { setValue(next); setActive(0); }
              }
              e.stopPropagation();
            }} />
        </div>
        <ul className="quick-input-list" role="listbox" ref={list}>
          {shown.map((row, i) => (
            <li key={row.id} role="option" aria-selected={i === active} aria-disabled={row.disabled || undefined}
              className={`quick-input-row${i === active ? ' active' : ''}${row.disabled ? ' disabled' : ''}${row.group && row.group !== shown[i - 1]?.group ? ' group-start' : ''}`}
              onPointerMove={() => setActive(i)} onPointerDown={e => e.preventDefault()}
              onClick={() => { setActive(i); if (!row.disabled) { void accept(i); } }}>
              {row.icon && <Codicon name={row.icon} />}
              <span className="quick-input-label">{row.label}</span>
              {row.description && <span className="quick-input-description">{row.description}</span>}
              {row.group && row.group !== shown[i - 1]?.group && <span className="quick-input-group">{row.group}</span>}
              {row.keybinding && <span className="quick-input-keybinding">{row.keybinding.split('+').map(k => <kbd key={k}>{k}</kbd>)}</span>}
            </li>
          ))}
          {!shown.length && request.mode !== 'pick' && <li className="quick-input-row empty">{commands ? 'No matching commands' : 'No matching results'}</li>}
        </ul>
      </div>
    </div>
  );
}
