// The activity bar: one button per side-bar view container, and the Manage (gear) menu at the bottom.

import { useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { activityBarActions, viewContainers } from '../../platform/contributions';
import type { MenuEntries } from '../../platform/contextMenu';
import { keybindingFor } from '../../platform/keybindings';
import { layout, toggleSideBarContainer } from '../layout';
import { Menu } from '../Menu';

export function ActivityBar() {
  const l = layout();
  const containers = viewContainers('sidebar');
  const active = l.sideBarVisible ? (l.sideBarContainer ?? containers[0]?.id) : null;
  const [manage, setManage] = useState<{ x: number; y: number } | null>(null);

  const manageEntries: MenuEntries = [
    { label: 'Command Palette...', keybinding: keybindingFor('workbench.action.showCommands'), run: () => void executeCommand('workbench.action.showCommands') },
    null,
    { label: 'Keyboard Shortcuts', run: () => void executeCommand('workbench.action.openGlobalKeybindings') },
    null,
    { label: 'Reset Layout', run: () => void executeCommand('workbench.action.resetLayout') },
  ];

  return (
    <nav className="activitybar" aria-label="Active View Switcher">
      <div className="activitybar-top" role="tablist">
        {containers.map(c => {
          const shortcut = keybindingFor(`workbench.view.${c.id}`);
          return (
            <button key={c.id} role="tab" aria-selected={active === c.id} title={shortcut ? `${c.title} (${shortcut})` : c.title}
              className={`activitybar-item${active === c.id ? ' checked' : ''}`} onClick={() => toggleSideBarContainer(c.id)}>
              <Codicon name={c.icon} />
            </button>
          );
        })}
      </div>
      <div className="activitybar-bottom">
        {activityBarActions().map(a => (
          <button key={a.id} className="activitybar-item" title={a.title} onClick={() => void executeCommand(a.command)}>
            <Codicon name={a.icon} />
          </button>
        ))}
        <button className={`activitybar-item${manage ? ' checked' : ''}`} title="Manage"
          onPointerDown={e => {
            e.preventDefault();
            if (manage) { setManage(null); return; }
            const r = e.currentTarget.getBoundingClientRect();
            setManage({ x: r.right, y: r.bottom });
          }}>
          <Codicon name="settings-gear" />
        </button>
      </div>
      {manage && <Menu entries={manageEntries} x={manage.x} y={manage.y - 140} label="Manage" onClose={() => setManage(null)} />}
    </nav>
  );
}
