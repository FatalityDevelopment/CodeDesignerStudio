// The console routes: the workbench's side of the CDP connection (target.ts).
//
//   GET  /api/console/status        the connection: idle, launching, connected (with Hello), exited, error
//   POST /api/console/launch        {name, program, args, cwd, files?}: start an emulator (args may hold ${portFile},
//                                   and ${file:<name>} for a temporary file holding files[name])
//   POST /api/console/attach        {address}: connect to an emulator already running (host:port)
//   POST /api/console/stop          stop the launched emulator (after it saves its media), or detach
//   POST /api/console/call          {service, method, request}: one CDP call (or one on an extension service, as
//                                   Network); bytes are base64 both ways
//   POST /api/console/read          {space, address, length}: a large range of memory as raw bytes
//                                   (application/octet-stream), read in parallel chunks (bulkRead.ts)
//   POST /api/console/collect       {service, method, request, limit?}: a server stream read to its end, as
//                                   {items: [...]}
//   POST /api/console/cds           {program, mode: check|compile, source, dir?, labels?}: CDS compiled by the
//                                   emulator (cds.ts), its JSON
//   POST /api/console/disasm        {program, path, offset, length, at}: a dump's words disassembled by the
//                                   emulator's CLI (disasm.ts), [{address, word, text}]
//   WS   /api/console/events        {type:'status'|'output'|'event'|'online'} as they happen ('online': lines of
//                                   the emulator's online servers' log); send {type:'input', port,
//                                   controls, pointers?} to set controller input
//   WS   /api/console/frames?fps=   binary frames: width, height, frame, screen id length (u32 LE), the
//                                   screen id, then RGBA

import type { IncomingMessage, ServerResponse } from 'node:http';
import type { WebSocket } from 'ws';
import { bulkRead, type ChunkReply } from './bulkRead.ts';
import { runCds } from './cds.ts';
import { runDisasm } from './disasm.ts';
import { describeError, SERVICES, statusCode, target, type ServiceName } from './target.ts';

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(body));
}

async function readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
  let body = '';
  for await (const chunk of req) {
    body += chunk;
    // Memory writes carry data; allow a whole RAM's worth as base64.
    if (body.length > 64 << 20) { throw new Error('Request too large'); }
  }
  return body ? JSON.parse(body) as Record<string, unknown> : {};
}

/** gRPC status codes as HTTP statuses for the proxy. */
function httpStatus(code: number | undefined): number {
  switch (code) {
    case 3: return 400; // INVALID_ARGUMENT
    case 5: return 404; // NOT_FOUND
    case 7: return 403; // PERMISSION_DENIED
    case 9: return 409; // FAILED_PRECONDITION
    case 12: return 501; // UNIMPLEMENTED
    case 4: return 504; // DEADLINE_EXCEEDED
    case 14: return 503; // UNAVAILABLE
    default: return 500;
  }
}

export async function handleConsoleRoutes(req: IncomingMessage, res: ServerResponse, url: URL): Promise<boolean> {
  if (!url.pathname.startsWith('/api/console/')) { return false; }
  try {
    switch (`${req.method} ${url.pathname}`) {
      case 'GET /api/console/status':
        json(res, 200, target.status);
        return true;
      case 'POST /api/console/launch': {
        const b = await readJson(req);
        const args = Array.isArray(b.args) ? b.args.filter((a): a is string => typeof a === 'string') : [];
        if (typeof b.program !== 'string' || !b.program.trim()) { json(res, 400, { error: 'The launch configuration has no program.' }); return true; }
        const files = Object.fromEntries(Object.entries(b.files && typeof b.files === 'object' ? b.files : {})
          .filter((e): e is [string, string] => typeof e[1] === 'string'));
        json(res, 200, await target.launch({
          name: typeof b.name === 'string' ? b.name : 'Emulator', program: b.program, args, cwd: typeof b.cwd === 'string' ? b.cwd : undefined, files,
        }));
        return true;
      }
      case 'POST /api/console/attach': {
        const b = await readJson(req);
        const address = typeof b.address === 'string' ? b.address.trim() : '';
        if (!/^[\w.-]+:\d{1,5}$/.test(address)) { json(res, 400, { error: 'An address is host:port, like 127.0.0.1:28100.' }); return true; }
        json(res, 200, await target.attach(address));
        return true;
      }
      case 'POST /api/console/stop':
        await target.shutdown();
        json(res, 200, target.status);
        return true;
      case 'POST /api/console/call': {
        const b = await readJson(req);
        const service = b.service as ServiceName;
        if (!SERVICES.includes(service) || typeof b.method !== 'string') { json(res, 400, { error: 'Unknown service or method.' }); return true; }
        try {
          json(res, 200, await target.call(service, b.method, b.request ?? {}));
        } catch (error) {
          json(res, httpStatus(statusCode(error)), { error: describeError(error), code: statusCode(error) });
        }
        return true;
      }
      case 'POST /api/console/read': {
        const b = await readJson(req);
        const space = b.space;
        const address = Number(b.address);
        const length = Number(b.length);
        if (typeof space !== 'string' || !space) { json(res, 400, { error: 'Name the memory space.' }); return true; }
        try {
          const data = await bulkRead(
            (at, size) => target.callBinary('Memory', 'Read', { range: { space, address: at, length: size } }) as Promise<ChunkReply>,
            address, length);
          res.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Content-Length': data.length, 'Cache-Control': 'no-store' });
          res.end(data);
        } catch (error) {
          const code = error instanceof RangeError ? 3 : statusCode(error);
          json(res, httpStatus(code), { error: describeError(error), code });
        }
        return true;
      }
      case 'POST /api/console/collect': {
        const b = await readJson(req);
        const service = b.service as ServiceName;
        if (!SERVICES.includes(service) || typeof b.method !== 'string') { json(res, 400, { error: 'Unknown service or method.' }); return true; }
        try {
          const limit = typeof b.limit === 'number' && b.limit > 0 ? Math.min(b.limit, 1_000_000) : 100_000;
          json(res, 200, { items: await target.collect(service, b.method, b.request ?? {}, limit) });
        } catch (error) {
          json(res, httpStatus(statusCode(error)), { error: describeError(error), code: statusCode(error) });
        }
        return true;
      }
      case 'POST /api/console/disasm': {
        const b = await readJson(req);
        if (typeof b.program !== 'string' || !b.program.trim() || typeof b.path !== 'string' || !b.path) {
          json(res, 400, { error: 'Disassembling a dump needs the emulator program and the file.' });
          return true;
        }
        try {
          json(res, 200, await runDisasm({ program: b.program, path: b.path, offset: Number(b.offset), length: Number(b.length), at: Number(b.at) }));
        } catch (error) {
          json(res, 502, { error: (error as Error).message });
        }
        return true;
      }
      case 'POST /api/console/cds': {
        const b = await readJson(req);
        const mode = b.mode === 'compile' ? 'compile' : 'check';
        if (typeof b.program !== 'string' || !b.program.trim() || typeof b.source !== 'string') {
          json(res, 400, { error: 'A CDS compile needs the emulator program and the source.' });
          return true;
        }
        const text = (v: unknown) => (typeof v === 'string' && v ? v : undefined);
        try {
          json(res, 200, await runCds({ program: b.program, mode, source: b.source, dir: text(b.dir), labels: text(b.labels) }));
        } catch (error) {
          json(res, 502, { error: (error as Error).message });
        }
        return true;
      }
      default:
        json(res, 404, { error: 'not found' });
        return true;
    }
  } catch (error) {
    json(res, 400, { error: (error as Error).message });
    return true;
  }
}

function send(socket: WebSocket, message: unknown): void {
  if (socket.readyState === socket.OPEN) { socket.send(JSON.stringify(message)); }
}

/** Status, emulator output and CDP events for one workbench window; controller input back. */
export function attachConsoleEvents(socket: WebSocket): void {
  send(socket, { type: 'status', status: target.status });
  send(socket, { type: 'output', lines: target.output });
  let events: ReturnType<typeof target.stream> = null;
  let online: ReturnType<typeof target.stream> = null;
  const follow = () => {
    events?.cancel();
    online?.cancel();
    events = online = null;
    if (target.status.state !== 'connected') { return; }
    events = target.stream('Session', 'Events', {});
    events?.on('data', event => send(socket, { type: 'event', event }));
    // A cancelled or broken stream ends here; a reconnect opens a new one.
    events?.on('error', () => {});
    // The online servers' log, from its start (an emulator without --online, or without the service, refuses it).
    online = target.stream('Online', 'Log', { backlog: true });
    online?.on('data', line => send(socket, { type: 'online', line }));
    online?.on('error', () => {});
  };
  follow();
  const offStatus = target.onStatus(status => { send(socket, { type: 'status', status }); follow(); });
  const offOutput = target.onOutput(line => send(socket, { type: 'output', lines: [line] }));
  socket.on('message', raw => {
    let message: { type?: string; port?: unknown; controls?: unknown; pointers?: unknown };
    try { message = JSON.parse(String(raw)); } catch { return; }
    if (message.type === 'input' && typeof message.port === 'string' && target.status.state === 'connected') {
      target.call('Input', 'Set', { port: message.port, controls: message.controls ?? {}, pointers: message.pointers ?? {} })
        .catch(error => send(socket, { type: 'inputError', error: describeError(error) }));
    }
  });
  socket.on('close', () => { offStatus(); offOutput(); events?.cancel(); online?.cancel(); });
}

/** Frame header: width, height, frame number and the screen id's length (u32 each, little-endian). */
export const FRAME_HEADER = 16;

/** A frame as a binary message: the header, the screen id (UTF-8; empty for all screens composed), then RGBA. */
export function frameMessage(frame: { width: number; height: number; frame: number; screen?: string; data: Buffer }): Buffer {
  const screen = Buffer.from(frame.screen ?? '', 'utf8');
  const header = Buffer.alloc(FRAME_HEADER);
  header.writeUInt32LE(frame.width, 0);
  header.writeUInt32LE(frame.height, 4);
  header.writeUInt32LE(frame.frame >>> 0, 8);
  header.writeUInt32LE(screen.length, 12);
  return Buffer.concat([header, screen, frame.data]);
}

/**
 * The game's frames as binary messages, latest first: a slow socket skips frames rather than queue them. Consoles
 * with several screens (the DS) send each screen as its own frame, so one frame of each may wait to be sent.
 */
export function attachConsoleFrames(socket: WebSocket, fps: number): void {
  let frames: ReturnType<typeof target.stream> = null;
  const follow = () => {
    frames?.cancel();
    frames = null;
    if (target.status.state !== 'connected') { return; }
    const screens = new Set<string>();
    frames = target.stream('Media', 'Frames', { format: 'IMAGE_FORMAT_RGBA8', max_fps: fps }, true);
    frames?.on('data', (frame: { width: number; height: number; frame: number; screen?: string; data: Buffer }) => {
      screens.add(frame.screen ?? '');
      // Skip a frame while the socket still has a frame of every screen to send.
      if (socket.readyState !== socket.OPEN || socket.bufferedAmount > frame.data.length * screens.size) { return; }
      socket.send(frameMessage(frame));
    });
    frames?.on('error', error => {
      if (statusCode(error) !== 1) { send(socket, { type: 'error', error: describeError(error) }); }
    });
  };
  follow();
  const offStatus = target.onStatus(() => follow());
  socket.on('close', () => { offStatus(); frames?.cancel(); });
}
