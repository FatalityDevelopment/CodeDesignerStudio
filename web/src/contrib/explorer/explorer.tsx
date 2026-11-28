// The Explorer container: Open Editors (every group's tabs) and the workspace folder's tree, as VS Code's.

import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import { registerView, registerViewContainer } from '../../platform/contributions';
import { basename } from '../../platform/fileSystem';
import { registerKeybinding } from '../../platform/keybindings';
import * as editors from '../../workbench/editorService';
import { collapseAll, ExplorerTree, refreshExplorer, startNewEntry } from '../files/explorerTree';
import { workspaceFolder } from '../files/workspace';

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
                  onClick={e => { e.stopPropagation(); void editors.closeEditor(g.id, t.key); }}>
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
    id: 'workbench.explorer.openEditorsView', containerId: 'explorer', name: 'Open Editors', order: 0, collapsed: true,
    render: () => <OpenEditors />,
    actions: [{ command: 'workbench.action.closeAllEditors', icon: 'close-all', title: 'Close All Editors' }],
  });
  registerView({
    id: 'workbench.explorer.fileView', containerId: 'explorer', order: 1,
    // The pane is named after the open folder, as in VS Code.
    get name() { const f = workspaceFolder(); return f ? basename(f) : 'No Folder Opened'; },
    render: () => <ExplorerTree />,
    actions: [
      { command: 'explorer.newFile', icon: 'new-file', title: 'New File...' },
      { command: 'explorer.newFolder', icon: 'new-folder', title: 'New Folder...' },
      { command: 'workbench.files.action.refreshFilesExplorer', icon: 'refresh', title: 'Refresh Explorer' },
      { command: 'workbench.files.action.collapseExplorerFolders', icon: 'collapse-all', title: 'Collapse Folders in Explorer' },
    ],
  });
  const hasFolder = () => !!workspaceFolder();
  registerCommand({ id: 'explorer.newFile', title: 'New File...', category: 'File', enabled: hasFolder, run: () => startNewEntry('file') });
  registerCommand({ id: 'explorer.newFolder', title: 'New Folder...', category: 'File', enabled: hasFolder, run: () => startNewEntry('folder') });
  registerCommand({ id: 'workbench.files.action.refreshFilesExplorer', title: 'Refresh Explorer', category: 'File', enabled: hasFolder, run: refreshExplorer });
  registerCommand({ id: 'workbench.files.action.collapseExplorerFolders', title: 'Collapse Folders in Explorer', category: 'File', enabled: hasFolder, run: collapseAll });
  registerKeybinding({ key: 'ctrl+shift+e', command: 'workbench.view.explorer' });
}
