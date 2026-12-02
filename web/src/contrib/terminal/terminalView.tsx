// The Terminal panel, as VS Code's: the active terminal, a tab list on the right when there are several, and the
// New Terminal (with a shell picker), Kill and Clear actions.

import { useEffect, useRef } from 'react';
import '@xterm/xterm/css/xterm.css';
import { Codicon } from '../../base/Codicon';
import { executeCommand, registerCommand } from '../../platform/commands';
import { registerMenuItem, registerView, registerViewContainer } from '../../platform/contributions';
import { showContextMenu } from '../../platform/contextMenu';
import { registerKeybinding } from '../../platform/keybindings';
import { showQuickPick } from '../../platform/quickInput';
import { layout, showPanelContainer, updateLayout } from '../../workbench/layout';
import {
  activeTerminalId, attach, clearTerminal, createTerminal, ensureTerminal, fitTerminal, focusTerminal, followTerminalSettings,
  killTerminal, loadProfiles, terminals,
} from './terminalService';

function TerminalHost({ id }: { id: number }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = host.current!;
    attach(id, el);
    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => fitTerminal(id));
    });
    observer.observe(el);
    return () => { observer.disconnect(); cancelAnimationFrame(frame); };
  }, [id]);
  const menu = (e: React.MouseEvent) => {
    const term = terminals().find(t => t.id === id)?.term;
    const selection = term?.getSelection() ?? '';
    showContextMenu(e, [
      { label: 'Copy', disabled: !selection, run: () => void navigator.clipboard?.writeText(selection) },
      { label: 'Paste', run: () => void navigator.clipboard?.readText().then(text => term?.paste(text)) },
      null,
      { label: 'Ask Claude about Selection', disabled: !selection, run: () => void executeCommand('chat.terminal.askAboutSelection', selection) },
      null,
      { label: 'Clear', run: () => clearTerminal(id) },
    ]);
  };
  return <div className="terminal-host" ref={host} onPointerDown={() => focusTerminal(id)} onContextMenu={menu} />;
}

function TerminalView() {
  const list = terminals();
  const activeId = activeTerminalId();
  const active = list.find(t => t.id === activeId) ?? list[list.length - 1];

  // The panel opening on Terminal with none running starts one, as VS Code does.
  useEffect(ensureTerminal, []);

  if (!active) { return <div className="view-empty">Starting terminal…</div>; }
  return (
    <div className="terminal-view">
      <div className="terminal-main"><TerminalHost key={active.id} id={active.id} /></div>
      {list.length > 1 && (
        <ul className="terminal-tabs" role="listbox" aria-label="Terminals">
          {list.map(t => (
            <li key={t.id} role="option" aria-selected={t.id === active.id}
              className={`terminal-tab${t.id === active.id ? ' active' : ''}${t.status === 'exited' ? ' exited' : ''}`}
              onClick={() => focusTerminal(t.id)}
              onContextMenu={e => showContextMenu(e, [
                { label: 'Clear', run: () => clearTerminal(t.id) },
                null,
                { label: 'Kill Terminal', run: () => killTerminal(t.id) },
              ])}>
              <Codicon name={t.icon} />
              <span className="terminal-tab-label">{t.title}</span>
              <button className="action terminal-tab-kill" title="Kill Terminal"
                onClick={e => { e.stopPropagation(); killTerminal(t.id); }}>
                <Codicon name="trash" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export async function newTerminal(profileId?: string, cwd?: string, command?: string): Promise<void> {
  // Made before the panel shows: a panel opening on no terminal starts a default one of its own, which would be
  // the one shown instead of this.
  const t = await createTerminal(profileId, cwd, command);
  showPanelContainer('terminal');
  focusTerminal(t.id);
}

export function activateTerminal(): void {
  followTerminalSettings();
  registerViewContainer({ id: 'terminal', title: 'Terminal', icon: 'terminal', location: 'panel', order: 20 });
  registerView({
    id: 'terminal', containerId: 'terminal', name: 'Terminal', order: 0, render: () => <TerminalView />,
    actions: [
      { command: 'workbench.action.terminal.new', icon: 'add', title: 'New Terminal' },
      { command: 'workbench.action.terminal.newWithProfile', icon: 'chevron-down', title: 'Launch Profile...' },
      { command: 'workbench.action.terminal.kill', icon: 'trash', title: 'Kill Terminal' },
    ],
  });

  registerCommand({ id: 'workbench.action.terminal.new', title: 'Create New Terminal', category: 'Terminal', icon: 'add', run: () => newTerminal() });
  registerCommand({
    id: 'workbench.action.terminal.newInFolder', title: 'Open in Integrated Terminal', category: 'Terminal', hidden: true,
    run: folder => newTerminal(undefined, typeof folder === 'string' ? folder : undefined),
  });
  registerCommand({
    id: 'workbench.action.terminal.newWithProfile', title: 'Create New Terminal (With Profile)', category: 'Terminal',
    run: async () => {
      const list = await loadProfiles();
      if (!list.length) { await newTerminal(); return; }
      const picked = await showQuickPick(list.map(p => ({ label: p.name, icon: p.icon, description: p.id })), 'Select the terminal profile to create');
      const profile = list.find(p => p.name === picked?.label);
      if (profile) { await newTerminal(profile.id); }
    },
  });
  registerCommand({
    id: 'workbench.action.terminal.kill', title: 'Kill the Active Terminal Instance', category: 'Terminal',
    enabled: () => activeTerminalId() !== null,
    run: () => { const id = activeTerminalId(); if (id !== null) { killTerminal(id); } },
  });
  registerCommand({
    id: 'workbench.action.terminal.clear', title: 'Clear', category: 'Terminal', enabled: () => activeTerminalId() !== null,
    run: () => { const id = activeTerminalId(); if (id !== null) { clearTerminal(id); } },
  });
  registerCommand({
    id: 'workbench.action.terminal.toggleTerminal', title: 'Toggle Terminal', category: 'View',
    run: () => {
      const l = layout();
      if (l.panelVisible && l.panelContainer === 'terminal') { updateLayout({ panelVisible: false }); return; }
      showPanelContainer('terminal');
      const id = activeTerminalId();
      if (id !== null) { focusTerminal(id); }
    },
  });

  registerKeybinding({ key: 'ctrl+`', command: 'workbench.action.terminal.toggleTerminal' });
  registerKeybinding({ key: 'ctrl+shift+`', command: 'workbench.action.terminal.new' });

  registerMenuItem({ menu: 'terminal', group: '1_create', order: 1, command: 'workbench.action.terminal.new', title: 'New Terminal' });
  registerMenuItem({ menu: 'terminal', group: '1_create', order: 2, command: 'workbench.action.terminal.newWithProfile', title: 'New Terminal With Profile...' });
  registerMenuItem({ menu: 'terminal', group: '2_manage', order: 1, command: 'workbench.action.terminal.clear', title: 'Clear Terminal' });
  registerMenuItem({ menu: 'terminal', group: '2_manage', order: 2, command: 'workbench.action.terminal.kill', title: 'Kill Terminal' });
}
