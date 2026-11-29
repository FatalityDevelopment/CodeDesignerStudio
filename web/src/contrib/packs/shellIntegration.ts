// Opening console workspaces from Windows: with console.fileAssociations on, every enabled console's workspace type
// (.cdps2, .cdn64 …) opens in Studio when double-clicked (server/src/shell). The file reaches the workbench tab
// used last over a socket, or arrives as ?open=<path> when Studio had to be opened for it.

import { effect, untracked } from '../../base/signals';
import { getSetting, registerConfiguration, settingsLoaded } from '../../platform/configuration';
import { consoles } from '../../platform/consoles';
import { registerCommand } from '../../platform/commands';
import { error as showError, info } from '../../platform/notifications';
import { workspaceExtension } from '../console/consoleWorkspace';
import { openFile } from '../files/files';
import { packsLoaded } from './packService';

export const ASSOCIATIONS_SETTING = 'console.fileAssociations';

interface AssociationsState { supported: boolean; extensions: string[] }

/** The workspace types Windows should open with Studio: the enabled consoles'. */
export function wantedAssociations(): Array<{ extension: string; description: string }> {
  return consoles().map(c => ({ extension: workspaceExtension(c.id), description: `${c.name} console workspace` }));
}

async function current(): Promise<AssociationsState> {
  return (await fetch('/api/associations')).json();
}

async function apply(list: Array<{ extension: string; description: string }>): Promise<AssociationsState> {
  const res = await fetch('/api/associations', { method: 'POST', body: JSON.stringify({ associations: list }) });
  const body = await res.json();
  if (!res.ok) { throw new Error(body.error); }
  return body;
}

/** Brings Windows in line with the setting and the enabled packs; register forces it (Studio moved). */
export async function syncAssociations(force = false): Promise<AssociationsState | undefined> {
  const on = getSetting<boolean>(ASSOCIATIONS_SETTING);
  const wanted = on ? wantedAssociations() : [];
  const now = await current();
  if (!now.supported) { return now; }
  const same = now.extensions.length === wanted.length && wanted.every(w => now.extensions.includes(w.extension));
  if (same && !force) { return now; }
  return apply(wanted);
}

/** Opens a file sent from outside, once the packs are known (they say which editor a file type opens in). */
function openRequested(path: string): void {
  const open = () => { openFile(path, { pinned: true }); window.focus(); };
  if (untracked(packsLoaded)) { open(); return; }
  const waiting = effect(() => {
    if (!packsLoaded()) { return; }
    queueMicrotask(() => { waiting.destroy(); open(); });
  });
}

/** Keeps a socket to the server for files opened from Windows, reconnecting if the server restarts. */
function connect(): void {
  const socket = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/workbench`);
  const focus = () => { if (socket.readyState === WebSocket.OPEN) { socket.send(JSON.stringify({ type: 'focus' })); } };
  socket.onopen = () => { if (document.hasFocus()) { focus(); } };
  socket.onmessage = e => {
    try {
      const m = JSON.parse(String(e.data)) as { type: string; path?: string };
      if (m.type === 'open' && m.path) { openRequested(m.path); }
    } catch { /* not ours */ }
  };
  window.addEventListener('focus', focus);
  socket.onclose = () => {
    window.removeEventListener('focus', focus);
    setTimeout(connect, 3000);
  };
}

export function activateShellIntegration(): void {
  registerConfiguration({
    id: 'shell', title: 'Windows', order: 16, properties: {
      [ASSOCIATIONS_SETTING]: {
        type: 'boolean', default: false,
        description: 'Open console workspaces (.cdps2, .cdn64 … for every enabled console) with Studio when they are double-clicked in Windows. Registered for your Windows account only; turning it off, or disabling a console\'s pack, takes its file type back.',
      },
    },
  });
  registerCommand({
    id: 'console.registerFileTypes', title: 'Register Console Workspace File Types with Windows', category: 'Consoles',
    run: async () => {
      try {
        const state = await syncAssociations(true);
        if (state && !state.supported) { info('File associations are only for Windows.'); return; }
        info(state?.extensions.length
          ? `Windows opens ${state.extensions.join(', ')} with Studio.`
          : `No file types registered: turn on Windows: File Associations (${ASSOCIATIONS_SETTING}) first.`);
      } catch (err) { showError(`File associations: ${(err as Error).message}`); }
    },
  });

  // Only once the settings and the packs are known, so nothing is taken back by a half-loaded start.
  effect(() => {
    if (!settingsLoaded() || !packsLoaded()) { return; }
    getSetting<boolean>(ASSOCIATIONS_SETTING);
    consoles();
    untracked(() => {
      void syncAssociations().catch(err => showError(`File associations: ${(err as Error).message}`));
    });
  });

  // Studio opened for a double-clicked file.
  const params = new URLSearchParams(location.search);
  const requested = params.get('open');
  if (requested) {
    params.delete('open');
    history.replaceState(null, '', `${location.pathname}${params.size ? `?${params}` : ''}${location.hash}`);
    openRequested(requested);
  }
  connect();
}
