// Files opened from outside (a double-clicked workspace, through open.ts): handed to the workbench tab used last,
// the way a second VS Code launch opens a file in the running window. Workbench tabs keep a socket open and say when
// they get focus.

import type { WebSocket } from 'ws';

const tabs: Array<{ socket: WebSocket; focusedAt: number }> = [];

/** A workbench tab connected: it receives {type: 'open', path} and sends {type: 'focus'}. */
export function attachWorkbench(socket: WebSocket): void {
  const tab = { socket, focusedAt: Date.now() };
  tabs.push(tab);
  socket.on('message', data => {
    try { if (JSON.parse(String(data)).type === 'focus') { tab.focusedAt = Date.now(); } } catch { /* not ours */ }
  });
  socket.on('close', () => { const i = tabs.indexOf(tab); if (i >= 0) { tabs.splice(i, 1); } });
}

/** Sends a file to the tab focused last; false when no tab is open. */
export function deliverOpen(path: string): boolean {
  const open = tabs.filter(t => t.socket.readyState === t.socket.OPEN).sort((a, b) => b.focusedAt - a.focusedAt);
  if (!open.length) { return false; }
  open[0].socket.send(JSON.stringify({ type: 'open', path }));
  return true;
}

export function workbenchTabs(): number {
  return tabs.length;
}
