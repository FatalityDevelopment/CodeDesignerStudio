// The workbench tabs' sockets. Files opened from outside (a double-clicked workspace, through open.ts) are handed to
// the tab used last, the way a second VS Code launch opens a file in the running window; and the AI's UI tools (the
// studio MCP server, mcp/studio.ts) run in that tab: {type:'ui', id, tool, args} out, {type:'ui-result', id, result
// | error} back. Tabs say when they get focus.

import type { WebSocket } from 'ws';

const tabs: Array<{ socket: WebSocket; focusedAt: number }> = [];

/** A workbench tab connected: it receives {type: 'open', path} and sends {type: 'focus'}. */
export function attachWorkbench(socket: WebSocket): void {
  const tab = { socket, focusedAt: Date.now() };
  tabs.push(tab);
  socket.on('message', data => {
    let m: { type?: string; id?: number; result?: unknown; error?: string };
    try { m = JSON.parse(String(data)); } catch { return; }
    if (m.type === 'focus') { tab.focusedAt = Date.now(); }
    if (m.type === 'ui-result' && typeof m.id === 'number') {
      const call = pending.get(m.id);
      if (!call) { return; }
      pending.delete(m.id);
      clearTimeout(call.timer);
      if (typeof m.error === 'string') { call.reject(new Error(m.error)); } else { call.resolve(m.result); }
    }
  });
  socket.on('close', () => { const i = tabs.indexOf(tab); if (i >= 0) { tabs.splice(i, 1); } });
}

function lastFocused() {
  return tabs.filter(t => t.socket.readyState === t.socket.OPEN).sort((a, b) => b.focusedAt - a.focusedAt)[0];
}

/** Sends a file to the tab focused last; false when no tab is open. */
export function deliverOpen(path: string): boolean {
  const tab = lastFocused();
  if (!tab) { return false; }
  tab.socket.send(JSON.stringify({ type: 'open', path }));
  return true;
}

interface PendingCall { resolve: (v: unknown) => void; reject: (e: Error) => void; timer: ReturnType<typeof setTimeout> }
const pending = new Map<number, PendingCall>();
let nextCall = 1;

/** Runs a UI tool in the tab focused last and answers what it returned. */
export function callWorkbench(tool: string, args: unknown, timeoutMs = 60_000): Promise<unknown> {
  const tab = lastFocused();
  if (!tab) { return Promise.reject(new Error('No Code Designer Studio window is open.')); }
  const id = nextCall++;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`${tool} did not answer in ${timeoutMs / 1000} s.`)); }, timeoutMs);
    pending.set(id, { resolve, reject, timer });
    tab.socket.send(JSON.stringify({ type: 'ui', id, tool, args }));
  });
}

export function workbenchTabs(): number {
  return tabs.length;
}
