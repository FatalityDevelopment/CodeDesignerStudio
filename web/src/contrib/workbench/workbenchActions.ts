// The workbench's own commands, keybindings and menu entries (layout toggles, editor management, the palette),
// with VS Code's command ids and default keys.

import { registerCommand } from '../../platform/commands';
import { getSetting, updateSetting } from '../../platform/configuration';
import { registerMenuItem, viewContainers, type MenuId } from '../../platform/contributions';
import { registerKeybinding } from '../../platform/keybindings';
import { info } from '../../platform/notifications';
import { showCommandPalette, showQuickOpen } from '../../platform/quickInput';
import { layout, resetLayout, showPanelContainer, updateLayout } from '../../workbench/layout';
import * as editors from '../../workbench/editorService';

interface Action {
  id: string;
  title: string;
  category?: string;
  run: () => unknown;
  keys?: string[];
  menu?: { menu: MenuId; group: string; order: number; title?: string; checked?: () => boolean };
  enabled?: () => boolean;
  icon?: string;
}

const hasEditor = () => editors.hasActiveEditor();
const multipleTabs = () => editors.editors().groups.some(g => g.tabs.length > 1) || editors.editors().groups.length > 1;

const ACTIONS: Action[] = [
  // The palette and quick open.
  { id: 'workbench.action.showCommands', title: 'Show All Commands', run: () => showCommandPalette(), keys: ['ctrl+shift+p', 'f1'],
    menu: { menu: 'view', group: '1_open', order: 1, title: 'Command Palette...' } },
  { id: 'workbench.action.quickOpen', title: 'Go to Editor...', run: () => showQuickOpen(), keys: ['ctrl+p', 'ctrl+e'],
    menu: { menu: 'go', group: '1_open', order: 1 } },

  // Layout.
  { id: 'workbench.action.toggleSidebarVisibility', title: 'Toggle Primary Side Bar Visibility', category: 'View', icon: 'layout-sidebar-left',
    run: () => updateLayout({ sideBarVisible: !layout().sideBarVisible }), keys: ['ctrl+b'],
    menu: { menu: 'view', group: '2_appearance', order: 1, title: 'Primary Side Bar', checked: () => layout().sideBarVisible } },
  { id: 'workbench.action.togglePanel', title: 'Toggle Panel Visibility', category: 'View', icon: 'layout-panel',
    run: () => updateLayout({ panelVisible: !layout().panelVisible, panelMaximized: false }), keys: ['ctrl+j'],
    menu: { menu: 'view', group: '2_appearance', order: 2, title: 'Panel', checked: () => layout().panelVisible } },
  { id: 'workbench.action.toggleAuxiliaryBar', title: 'Toggle Secondary Side Bar Visibility', category: 'View',
    run: () => updateLayout({ auxiliaryBarVisible: !layout().auxiliaryBarVisible }), keys: ['ctrl+alt+b'],
    menu: { menu: 'view', group: '2_appearance', order: 1.5, title: 'Secondary Side Bar', checked: () => layout().auxiliaryBarVisible } },
  { id: 'workbench.action.toggleMaximizedPanel', title: 'Toggle Maximized Panel', category: 'View',
    run: () => updateLayout({ panelVisible: true, panelMaximized: !layout().panelMaximized }),
    menu: { menu: 'view', group: '2_appearance', order: 3, title: 'Maximize Panel', checked: () => layout().panelVisible && layout().panelMaximized } },
  { id: 'workbench.action.toggleStatusbarVisibility', title: 'Toggle Status Bar Visibility', category: 'View',
    run: () => updateSetting('workbench.statusBar.visible', !getSetting<boolean>('workbench.statusBar.visible')),
    menu: { menu: 'view', group: '2_appearance', order: 4, title: 'Status Bar', checked: () => getSetting<boolean>('workbench.statusBar.visible') } },
  { id: 'workbench.action.resetLayout', title: 'Reset View Locations', category: 'View', run: resetLayout,
    menu: { menu: 'view', group: '2_appearance', order: 9, title: 'Reset Layout' } },
  { id: 'workbench.action.focusSideBar', title: 'Focus into Primary Side Bar', category: 'View',
    run: () => updateLayout({ sideBarVisible: true }), keys: ['ctrl+0'] },

  // Editors.
  { id: 'workbench.action.closeActiveEditor', title: 'Close Editor', category: 'View', run: editors.closeActiveEditor,
    keys: ['ctrl+w', 'ctrl+f4'], enabled: () => hasEditor() || editors.editors().groups.length > 1,
    menu: { menu: 'file', group: '6_close', order: 1 } },
  { id: 'workbench.action.closeAllEditors', title: 'Close All Editors', category: 'View', run: editors.closeAllEditors,
    keys: ['ctrl+shift+w'], enabled: hasEditor, menu: { menu: 'file', group: '6_close', order: 2 } },
  { id: 'workbench.action.splitEditor', title: 'Split Editor', category: 'View',
    run: () => editors.splitGroup(editors.editors().activeGroupId), keys: ['ctrl+\\'], enabled: hasEditor,
    menu: { menu: 'view', group: '3_editor', order: 1, title: 'Split Editor Right' } },
  { id: 'workbench.action.nextEditor', title: 'Open Next Editor', category: 'View', run: () => editors.cycleEditor(1),
    keys: ['ctrl+pagedown', 'ctrl+tab'], enabled: multipleTabs, menu: { menu: 'go', group: '2_editors', order: 1, title: 'Next Editor' } },
  { id: 'workbench.action.previousEditor', title: 'Open Previous Editor', category: 'View', run: () => editors.cycleEditor(-1),
    keys: ['ctrl+pageup', 'ctrl+shift+tab'], enabled: multipleTabs, menu: { menu: 'go', group: '2_editors', order: 2, title: 'Previous Editor' } },
  { id: 'workbench.action.keepEditor', title: 'Keep Editor', category: 'View', enabled: hasEditor,
    run: () => { const s = editors.editors(); const g = s.groups.find(x => x.id === s.activeGroupId); if (g?.activeKey) { editors.pinEditor(g.id, g.activeKey); } } },

  // Help.
  { id: 'workbench.action.showAboutDialog', title: 'About', category: 'Help',
    run: () => info('Code Designer 0.1.0: a PlayStation 2 debugger workbench for Ps2Emulator.'),
    menu: { menu: 'help', group: '9_about', order: 1 } },
];

export function activateWorkbenchActions(): void {
  for (const a of ACTIONS) {
    registerCommand({ id: a.id, title: a.title, category: a.category, run: a.run, enabled: a.enabled, icon: a.icon });
    for (const key of a.keys ?? []) { registerKeybinding({ key, command: a.id }); }
    if (a.menu) { registerMenuItem({ ...a.menu, command: a.id }); }
  }
  registerMenuItem({ menu: 'help', group: '1_commands', order: 1, command: 'workbench.action.showCommands', title: 'Show All Commands' });
}

/**
 * Each view container gets a `workbench.view.<id>` command (VS Code's `View: Show Explorer`), and the panel ones
 * a View menu entry. Called after the features registered their containers.
 */
export function activateContainerCommands(): void {
  viewContainers('sidebar').forEach((c, i) => {
    registerCommand({ id: `workbench.view.${c.id}`, title: `Show ${c.title}`, category: 'View',
      run: () => updateLayout({ sideBarVisible: true, sideBarContainer: c.id }) });
    registerMenuItem({ menu: 'view', group: '1_views', order: i, command: `workbench.view.${c.id}`, title: c.title });
  });
  viewContainers('panel').forEach((c, i) => {
    registerCommand({ id: `workbench.view.${c.id}`, title: `Show ${c.title}`, category: 'View', run: () => showPanelContainer(c.id) });
    registerMenuItem({ menu: 'view', group: '1_views_panel', order: i, command: `workbench.view.${c.id}`, title: c.title });
  });
}
