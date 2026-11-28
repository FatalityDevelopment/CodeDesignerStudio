// The Explorer container. For now it holds Open Editors (as VS Code's), listing every group's tabs; the project and
// memory-region views move in here and beside it as features arrive.

import { Codicon } from '../../base/Codicon';
import { registerView, registerViewContainer } from '../../platform/contributions';
import { registerKeybinding } from '../../platform/keybindings';
import * as editors from '../../workbench/editorService';

function OpenEditors() {
  const state = editors.editors();
  const groups = state.groups.filter(g => g.tabs.length);
  if (!groups.length) { return <p className="view-empty">No editors are open.</p>; }
  return (
    <ul className="list" role="tree">
      {groups.map((g, gi) => (
        <li key={g.id} role="treeitem" aria-expanded>
          {state.groups.length > 1 && <div className="list-row list-group">Group {gi + 1}</div>}
          <ul role="group">
            {g.tabs.map(t => (
              <li key={t.key} role="treeitem" aria-selected={g.id === state.activeGroupId && g.activeKey === t.key}
                className={`list-row${g.activeKey === t.key ? ' selected' : ''}${g.id === state.activeGroupId && g.activeKey === t.key ? ' focused' : ''}${t.preview ? ' preview' : ''}`}
                onClick={() => editors.activateEditor(g.id, t.key)}>
                <button className="action list-row-close" title="Close Editor"
                  onClick={e => { e.stopPropagation(); editors.closeEditor(g.id, t.key); }}>
                  <Codicon name={t.dirty ? 'circle-filled' : 'close'} />
                </button>
                {t.input.icon && <Codicon name={t.input.icon} />}
                <span className="list-row-label">{t.input.title}</span>
                {t.input.description && <span className="list-row-description">{t.input.description}</span>}
              </li>
            ))}
          </ul>
        </li>
      ))}
    </ul>
  );
}

export function activateExplorer(): void {
  registerViewContainer({ id: 'explorer', title: 'Explorer', icon: 'files', location: 'sidebar', order: 0 });
  registerView({
    id: 'workbench.explorer.openEditorsView', containerId: 'explorer', name: 'Open Editors', order: 0, render: () => <OpenEditors />,
    actions: [{ command: 'workbench.action.closeAllEditors', icon: 'close-all', title: 'Close All Editors' }],
  });
  registerKeybinding({ key: 'ctrl+shift+e', command: 'workbench.view.explorer' });
}
