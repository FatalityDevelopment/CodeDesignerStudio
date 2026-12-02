// The Code Designer Bridge, for the emulator Studio is connected to: the JSON-lines TCP protocol Code Designer's
// PCSX2 bridge served on 127.0.0.1:8765, so the scripts in a Mods folder (bots, ESP, CDS installers) run unchanged
// against this emulator. Each line is a request object, each reply one line back; a connection may carry several.
//
//   READMEM     {Address, Length, Region: "ee"}   → {Success, Data: base64}
//   WRITEMEM    {Address, Data: hex, Region: "ee"} → {Success, Message}
//   SCANPATTERN {SearchPattern: [bytes], Region}   → {Success, MatchAddresses: [EE RAM offsets]}
//   PAUSE / RESUME                                 → {Success}
//   COMPILECDS  {Data: source}                     → {Success, Results: [{Success, Hex: "AAAAAAAA VVVVVVVV", Line}],
//                                                     Diagnostics: [{Severity, Message, Line, Column, Code}]}
//
// Addresses are the EE's (as the game sees them); a scan covers EE RAM and reports offsets in it, as Code Designer's.

import { createServer, type Server, type Socket } from 'node:net';
import { runCds } from './cds.ts';
import { target } from './target.ts';

export const BRIDGE_PORT = Number(process.env.CDS_BRIDGE_PORT) || 8765;
const EE_RAM = 32 << 20;
/** Bytes a single read asks the emulator for. */
const CHUNK = 4 << 20;
/** Matches reported at most. */
const MAX_MATCHES = 100_000;

type Request = Record<string, unknown>;
type Reply = Record<string, unknown>;

const num = (v: unknown): number => (typeof v === 'number' ? v : typeof v === 'string' ? Number(v.startsWith('0x') ? v : Number(v)) : NaN);

function connected(): void {
  if (target.status.state !== 'connected') {
    throw new Error('No emulator is connected: start one from Code Designer Studio first.');
  }
}

async function read(address: number, length: number): Promise<Buffer> {
  const parts: Buffer[] = [];
  for (let at = 0; at < length; at += CHUNK) {
    const n = Math.min(CHUNK, length - at);
    const reply = await target.call('Memory', 'Read', { range: { space: 'ee', address: address + at, length: n }, peek: true }) as { data?: string };
    parts.push(Buffer.from(reply.data ?? '', 'base64'));
  }
  return Buffer.concat(parts);
}

/** Every offset in EE RAM where `pattern` starts, reading the RAM a chunk at a time (chunks overlap by the
 *  pattern's length so no match is cut in two). */
export function findAll(haystack: Buffer, pattern: Buffer, base: number, out: number[], limit = MAX_MATCHES): void {
  for (let at = haystack.indexOf(pattern); at >= 0 && out.length < limit; at = haystack.indexOf(pattern, at + 1)) {
    out.push(base + at);
  }
}

async function scan(pattern: Buffer): Promise<number[]> {
  const matches: number[] = [];
  const overlap = pattern.length - 1;
  for (let at = 0; at < EE_RAM && matches.length < MAX_MATCHES; at += CHUNK) {
    const length = Math.min(CHUNK + overlap, EE_RAM - at);
    const reply = await target.call('Memory', 'Read', { range: { space: 'ee-ram', address: at, length }, peek: true }) as { data?: string };
    const found: number[] = [];
    findAll(Buffer.from(reply.data ?? '', 'base64'), pattern, at, found);
    // A match in the overlap is found again by the next chunk.
    for (const m of found) { if (m < at + CHUNK) { matches.push(m); } }
  }
  return matches.slice(0, MAX_MATCHES);
}

const SEVERITY: Record<string, number> = { hint: 0, info: 0, warning: 1, error: 2 };

/** The emulator's `cds compile --json` output as Code Designer's COMPILECDS reply. */
export function compileReply(out: {
  codes?: Array<{ code: string; value: string; line?: number }>; errors?: boolean;
  diagnostics?: Array<{ severity?: string; message?: string; line?: number; column?: number; code?: string }>;
}): Reply {
  return {
    Success: !out.errors,
    Results: (out.codes ?? []).map(c => ({ Success: true, Hex: `${c.code} ${c.value}`, Line: c.line })),
    Diagnostics: (out.diagnostics ?? []).map(d => ({
      Severity: SEVERITY[d.severity ?? 'error'] ?? 2, Message: d.message, Line: d.line, Column: d.column, Code: d.code,
    })),
  };
}

export async function handle(request: Request): Promise<Reply> {
  const command = String(request.Command ?? '').toUpperCase();
  const region = String(request.Region ?? 'ee').toLowerCase();
  if (region !== 'ee' && region !== '') { throw new Error(`Only the EE's memory is served (Region "ee"), not "${region}".`); }
  switch (command) {
    case 'READMEM': {
      connected();
      const address = num(request.Address);
      const length = num(request.Length);
      if (!Number.isFinite(address) || !(length > 0) || length > EE_RAM) { throw new Error('READMEM needs Address and a Length of 1 to 32 MiB.'); }
      return { Success: true, Data: (await read(address >>> 0, length)).toString('base64') };
    }
    case 'WRITEMEM': {
      connected();
      const address = num(request.Address);
      const hex = String(request.Data ?? '').replace(/\s+/g, '');
      if (!Number.isFinite(address) || !hex || hex.length % 2 || /[^0-9a-f]/i.test(hex)) { throw new Error('WRITEMEM needs Address and Data as hex bytes.'); }
      const data = Buffer.from(hex, 'hex');
      const reply = await target.call('Memory', 'Write', { address: { space: 'ee', address: address >>> 0 }, data: data.toString('base64') }) as { written?: number };
      return { Success: true, Message: `wrote ${reply.written ?? data.length} byte(s) at 0x${(address >>> 0).toString(16).toUpperCase().padStart(8, '0')}` };
    }
    case 'SCANPATTERN': {
      connected();
      const bytes = Array.isArray(request.SearchPattern) ? request.SearchPattern.map(Number) : [];
      if (!bytes.length || bytes.some(b => !Number.isInteger(b) || b < 0 || b > 255)) { throw new Error('SCANPATTERN needs SearchPattern as a list of bytes.'); }
      return { Success: true, MatchAddresses: await scan(Buffer.from(bytes)) };
    }
    case 'PAUSE':
    case 'RESUME':
      connected();
      await target.call('Execution', command === 'PAUSE' ? 'Pause' : 'Resume', {});
      return { Success: true };
    case 'COMPILECDS': {
      if (!target.program) { throw new Error('COMPILECDS uses the emulator\'s CDS compiler: start the emulator from Studio first.'); }
      const out = await runCds({ program: target.program, mode: 'compile', source: String(request.Data ?? '') });
      return compileReply(out as Parameters<typeof compileReply>[0]);
    }
    default:
      throw new Error(`Unknown command "${command}" (this bridge serves READMEM, WRITEMEM, SCANPATTERN, PAUSE, RESUME and COMPILECDS).`);
  }
}

function serve(socket: Socket): void {
  socket.setEncoding('utf8');
  let pending = '';
  let queue = Promise.resolve();
  socket.on('data', (text: string) => {
    pending += text;
    let newline: number;
    while ((newline = pending.indexOf('\n')) >= 0) {
      const line = pending.slice(0, newline).trim();
      pending = pending.slice(newline + 1);
      if (!line) { continue; }
      // Requests on one connection are answered in order.
      queue = queue.then(async () => {
        let reply: Reply;
        let command = '';
        try {
          const request = JSON.parse(line) as Request;
          command = String(request.Command ?? '').toUpperCase();
          reply = { Command: command, ...await handle(request) };
        } catch (error) {
          const message = (error as Error).message;
          reply = { Success: false, Command: command, Error: message, Message: message };
        }
        if (!socket.destroyed) { socket.write(`${JSON.stringify(reply)}\n`); }
      });
    }
  });
  socket.on('error', () => {});
}

/** Starts the bridge; a port already taken (Code Designer's own bridge running) leaves it off. */
export function startBridge(port = BRIDGE_PORT): Server {
  const server = createServer(serve);
  server.on('error', error => console.warn(`Code Designer Bridge not started on 127.0.0.1:${port}: ${(error as Error).message}`));
  server.listen(port, '127.0.0.1', () => console.log(`Code Designer Bridge on 127.0.0.1:${port}`));
  return server;
}
