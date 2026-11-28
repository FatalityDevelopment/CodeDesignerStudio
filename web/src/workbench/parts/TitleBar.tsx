// The title bar: the app icon, the menu bar (File, Edit, ... built from registered menu items), the command
// centre (opens quick open) and the layout toggles, as VS Code's custom title bar.

import { useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { commandLabel, executeCommand, getCommand, isEnabled } from '../../platform/commands';
import { MENUS, menuGroups, type MenuId } from '../../platform/contributions';
import type { MenuEntries } from '../../platform/contextMenu';
import { keybindingFor } from '../../platform/keybindings';
import { showQuickOpen } from '../../platform/quickInput';
import { layout } from '../layout';
import { Menu } from '../Menu';

const MENU_TITLES: Record<MenuId, string> = {
  file: 'File', edit: 'Edit', selection: 'Selection', view: 'View', go: 'Go', run: 'Run', terminal: 'Terminal', help: 'Help',
};

export function menuEntries(menu: MenuId): MenuEntries {
  const entries: MenuEntries = [];
  for (const group of menuGroups(menu)) {
    if (entries.length) { entries.push(null); }
    for (const item of group) {
      const command = getCommand(item.command);
      if (!command) { continue; }
      entries.push({
        label: item.title ?? command.title,
        keybinding: keybindingFor(command.id),
        disabled: !isEnabled(command),
        checked: item.checked?.(),
        run: () => void executeCommand(command.id),
      });
    }
  }
  return entries;
}

export function TitleBar() {
  const [open, setOpen] = useState<{ menu: MenuId; x: number; y: number } | null>(null);
  const menus = MENUS.filter(m => menuGroups(m).length > 0);
  const l = layout();

  const openMenu = (menu: MenuId) => {
    const button = document.querySelector<HTMLElement>(`[data-menu="${menu}"]`);
    const r = button?.getBoundingClientRect();
    setOpen({ menu, x: r?.left ?? 0, y: r?.bottom ?? 30 });
  };

  // VS Code's layout toggles: the icon shows whether the part is on.
  const toggle = (id: string, icon: string, on: boolean) => {
    const command = getCommand(id);
    const key = keybindingFor(id);
    return command && (
      <button className="titlebar-action" aria-pressed={on} title={`${commandLabel(command)}${key ? ` (${key})` : ''}`}
        onClick={() => void executeCommand(id)}>
        <Codicon name={on ? icon : `${icon}-off`} />
      </button>
    );
  };

  return (
    <header className="titlebar">
      <div className="titlebar-left">
        <img className="titlebar-icon" src="/codedesigner-icon.png" alt="" />
        <nav className="menubar" role="menubar">
          {menus.map(menu => (
            <button key={menu} data-menu={menu} role="menuitem"
              className={`menubar-item${open?.menu === menu ? ' open' : ''}`}
              onPointerDown={e => { e.preventDefault(); if (open?.menu === menu) { setOpen(null); } else { openMenu(menu); } }}
              onPointerEnter={() => { if (open && open.menu !== menu) { openMenu(menu); } }}>
              {MENU_TITLES[menu]}
            </button>
          ))}
        </nav>
      </div>
      <div className="titlebar-center">
        <button className="command-center" onClick={() => showQuickOpen()} title={`Search (${keybindingFor('workbench.action.quickOpen') ?? ''})`}>
          <Codicon name="search" />
          <span>Code Designer</span>
        </button>
      </div>
      <div className="titlebar-right">
        {toggle('workbench.action.toggleSidebarVisibility', 'layout-sidebar-left', l.sideBarVisible)}
        {toggle('workbench.action.togglePanel', 'layout-panel', l.panelVisible)}
        {toggle('workbench.action.toggleAuxiliaryBar', 'layout-sidebar-right', l.auxiliaryBarVisible)}
      </div>
      {open && (
        <Menu entries={menuEntries(open.menu)} x={open.x} y={open.y} label={MENU_TITLES[open.menu]}
          onClose={() => setOpen(null)}
          onNavigate={d => openMenu(menus[(menus.indexOf(open.menu) + d + menus.length) % menus.length])} />
      )}
    </header>
  );
}
