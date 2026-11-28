// The Keyboard Shortcuts editor (read-only for now): every command with its keys, searchable, as VS Code's.

import { useState } from 'react';
import { allCommands, commandLabel, executeCommand, registerCommand } from '../../platform/commands';
import { registerEditorType, registerMenuItem } from '../../platform/contributions';
import { allKeybindings, formatKeybinding } from '../../platform/keybindings';
import { matchesQuery } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';

function KeybindingsEditor() {
  const [query, setQuery] = useState('');
  const bindings = allKeybindings();
  const rows = allCommands()
    .filter(c => !c.hidden)
    .map(c => ({ command: c, keys: bindings.filter(b => b.command === c.id && !b.args).map(b => formatKeybinding(b.key)) }))
    .filter(r => matchesQuery(`${commandLabel(r.command)} ${r.command.id} ${r.keys.join(' ')}`, query))
    .sort((a, b) => commandLabel(a.command).localeCompare(commandLabel(b.command)));
  return (
    <div className="keybindings-editor">
      <input className="input keybindings-search" placeholder="Type to search in keybindings" value={query}
        onChange={e => setQuery(e.target.value)} aria-label="Search keybindings" spellCheck={false} />
      <div className="table-scroll">
        <table className="table">
          <thead><tr><th>Command</th><th>Keybinding</th><th>Command ID</th></tr></thead>
          <tbody>
            {rows.map(r => (
              <tr key={r.command.id} onDoubleClick={() => void executeCommand(r.command.id)} title="Double-click to run">
                <td>{commandLabel(r.command)}</td>
                <td>{r.keys.map(k => <span key={k} className="keybinding">{k.split('+').map(p => <kbd key={p}>{p}</kbd>)}</span>)}</td>
                <td className="muted">{r.command.id}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

export function activateKeybindingsEditor(): void {
  registerEditorType({ typeId: 'workbench.keybindings', render: () => <KeybindingsEditor /> });
  registerCommand({
    id: 'workbench.action.openGlobalKeybindings', title: 'Open Keyboard Shortcuts', category: 'Preferences',
    run: () => editors.openEditor({ typeId: 'workbench.keybindings', resource: 'keybindings', title: 'Keyboard Shortcuts', icon: 'keyboard' }),
  });
  registerMenuItem({ menu: 'help', group: '2_reference', order: 1, command: 'workbench.action.openGlobalKeybindings', title: 'Keyboard Shortcuts' });
}
