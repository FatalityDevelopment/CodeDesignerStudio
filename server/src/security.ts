// Who may talk to the server. A terminal is a shell, so a request from anywhere but the workbench must be refused:
// - it listens on loopback only;
// - the Host header must name loopback on one of our ports (against DNS rebinding: a page on evil.example whose
//   name resolves to 127.0.0.1 still sends `Host: evil.example`);
// - a browser's Origin, when sent, must be the workbench's own (a page on another site cannot open a WebSocket to
//   us and drive a shell). Requests without an Origin are not from a browser page.

const LOOPBACK_NAMES = new Set(['127.0.0.1', 'localhost', '[::1]']);

export interface Allowed {
  /** Ports the workbench is served on: this server's, and the Vite dev server's. */
  ports: number[];
}

function loopbackOnPort(hostAndPort: string, ports: number[]): boolean {
  const match = /^(\[[^\]]+\]|[^:]+)(?::(\d+))?$/.exec(hostAndPort.toLowerCase());
  if (!match) { return false; }
  const [, name, port] = match;
  return LOOPBACK_NAMES.has(name) && port !== undefined && ports.includes(Number(port));
}

export function isAllowedHost(host: string | undefined, allowed: Allowed): boolean {
  return !!host && loopbackOnPort(host, allowed.ports);
}

export function isAllowedOrigin(origin: string | undefined, allowed: Allowed): boolean {
  if (origin === undefined) { return true; }
  let url: URL;
  try { url = new URL(origin); } catch { return false; }
  return url.protocol === 'http:' && loopbackOnPort(url.host, allowed.ports);
}

export function isAllowedRequest(headers: { host?: string; origin?: string }, allowed: Allowed): boolean {
  return isAllowedHost(headers.host, allowed) && isAllowedOrigin(headers.origin, allowed);
}
