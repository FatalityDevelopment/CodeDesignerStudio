// The workbench tab's socket to the server (/api/workbench, server/src/shell/openRequests.ts): files opened from
// outside arrive on it ({type:'open'}), and so do the AI's UI tool calls ({type:'ui'}); the tab says when it gets
// focus, so the server sends both to the window used last. Reconnects when the server restarts.

import { toDisposable, type Disposable } from '../base/disposable';

type Handler = (message: Record<string, unknown>) => void;

const handlers = new Map<string, Set<Handler>>();
let socket: WebSocket | null = null;
let started = false;

/** Calls `handler` with each message of `type` the server sends. */
export function onWorkbenchMessage(type: string, handler: Handler): Disposable {
  let set = handlers.get(type);
  if (!set) { set = new Set(); handlers.set(type, set); }
  set.add(handler);
  return toDisposable(() => set!.delete(handler));
}

/** Sends a message to the server; dropped while disconnected. */
export function sendWorkbench(message: Record<string, unknown>): void {
  if (socket?.readyState === WebSocket.OPEN) { socket.send(JSON.stringify(message)); }
}

function connect(): void {
  const s = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/workbench`);
  socket = s;
  const focus = () => sendWorkbench({ type: 'focus' });
  s.onopen = () => { if (document.hasFocus()) { focus(); } };
  s.onmessage = e => {
    let m: Record<string, unknown>;
    try { m = JSON.parse(String(e.data)); } catch { return; }
    for (const h of handlers.get(String(m.type)) ?? []) { h(m); }
  };
  window.addEventListener('focus', focus);
  s.onclose = () => {
    window.removeEventListener('focus', focus);
    if (socket === s) { socket = null; }
    setTimeout(connect, 3000);
  };
}

/** Opens the socket (once). */
export function connectWorkbench(): void {
  if (started) { return; }
  started = true;
  connect();
}
