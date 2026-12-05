// Runs a Disassembly search against the emulator: reads the range a chunk at a time (a few requests at once) and
// reports matches as they are found, so the first can be shown while the rest of a long search runs. Memory modes
// find everything once the range is read. The text modes ask the emulator to search its disassembly (Code.Search,
// capability code.search), passing the addresses of labels whose names match so branches to them count; an emulator
// without it has the range disassembled here, a block at a time, skipping blocks that are all zero.

import { cdp, readMemoryBulk } from './consoleService';
import { fromBase64, type Instruction } from './cdp';
import { findPattern, findRefs, labelEnd, lineText, parseBytePattern, stringPattern, textMatcher, type SearchMode } from './disasmSearch';

/** Where a search stands. */
export interface SearchState {
  /** Match addresses, ascending. */
  matches: number[];
  /** 0..1 of the range searched. */
  progress: number;
  done: boolean;
  error?: string;
  /** Matches stopped at MAX_MATCHES. */
  truncated?: boolean;
}

/** Bytes read per request. */
const CHUNK = 1 << 20;
/** Requests in flight at once. */
const PARALLEL = 4;
/** Instructions disassembled per request (the most CDP servers give at once is often 4096). */
const LINES = 4096;
/** Matches kept, at most. */
export const MAX_MATCHES = 10_000;

export interface SearchRequest {
  cpu: string;
  space: string;
  range: { start: number; length: number };
  mode: SearchMode;
  query: string;
  /** Bytes per instruction, for the text modes' block size (4 on MIPS). */
  instructionSize: number;
  /** The label at an address and the name a branch's target has, for the text modes. */
  label: (address: number) => string;
  comment: (instruction: Instruction) => string;
  /** The space's labels by address, for the text modes on an emulator that searches (their names are matched here). */
  labels: ReadonlyArray<{ address: number; name: string; size?: number }>;
  /** The emulator searches its own disassembly (code.search). */
  serverSearch: boolean;
}

/** Runs `tasks` with at most PARALLEL at once, stopping early when `cancelled()`. */
async function pool(tasks: Array<() => Promise<void>>, cancelled: () => boolean): Promise<void> {
  let next = 0;
  const worker = async () => {
    while (next < tasks.length && !cancelled()) { await tasks[next++](); }
  };
  await Promise.all(Array.from({ length: Math.min(PARALLEL, tasks.length) }, worker));
}

/** Bytes per bulk read: progress shows between them, and cancelling stops after the one in flight. */
const BULK = 32 << 20;

/**
 * Reads the range into one buffer; unreadable bytes stay zero. An emulator's memory comes raw from the server in
 * large pieces (readMemoryBulk); a memory dump's, or a server without bulk reads, a chunk at a time.
 */
async function readRange(space: string, start: number, length: number, progress: (done: number) => void, cancelled: () => boolean): Promise<Uint8Array> {
  const data = new Uint8Array(length);
  for (let offset = 0; offset < length && !cancelled(); offset += BULK) {
    const size = Math.min(BULK, length - offset);
    const bytes = await readMemoryBulk(space, start + offset, size);
    if (!bytes) {
      if (offset === 0) { return readChunked(space, start, length, progress, cancelled, data); }
      throw new Error('Reading memory stopped partway.');
    }
    data.set(bytes.subarray(0, size), offset);
    progress((offset + size) / length);
  }
  return data;
}

async function readChunked(space: string, start: number, length: number, progress: (done: number) => void, cancelled: () => boolean, data: Uint8Array): Promise<Uint8Array> {
  let read = 0;
  const tasks = Array.from({ length: Math.ceil(length / CHUNK) }, (_, i) => async () => {
    const offset = i * CHUNK;
    const size = Math.min(CHUNK, length - offset);
    const reply = await cdp<{ data: string; unreadable: Array<{ offset: number; length: number }> }>('Memory', 'Read', {
      range: { space, address: start + offset, length: size },
    });
    const bytes = fromBase64(reply.data);
    data.set(bytes.subarray(0, size), offset);
    for (const u of reply.unreadable) { data.fill(0, offset + u.offset, offset + u.offset + u.length); }
    read += size;
    progress(read / length);
  });
  await pool(tasks, cancelled);
  return data;
}

/** Starts a search; `update` gets its state as it goes. Returns a function that cancels it. */
export function runSearch(request: SearchRequest, update: (state: SearchState) => void): () => void {
  let cancelled = false;
  const isCancelled = () => cancelled;
  const { start, length } = request.range;
  const send = (state: SearchState) => { if (!cancelled) { update(state); } };
  const fail = (error: string) => send({ matches: [], progress: 1, done: true, error });

  const memory = async (find: (data: Uint8Array) => number[]) => {
    const data = await readRange(request.space, start, length, p => send({ matches: [], progress: p * 0.95, done: false }), isCancelled);
    if (cancelled) { return; }
    const found = find(data);
    send({ matches: found.slice(0, MAX_MATCHES), progress: 1, done: true, truncated: found.length > MAX_MATCHES });
  };

  const served = async (match: (line: string) => boolean) => {
    const named = request.labels.flatMap((l, k) => (match(l.name) ? [{ label: l, end: labelEnd(request.labels, k) }] : []));
    const reply = await cdp<{ addresses: number[]; truncated: boolean }>('Code', 'Search', {
      cpu: request.cpu, range: { space: request.space, address: start, length }, pattern: request.query.trim(),
      regex: request.mode === 'regex', limit: MAX_MATCHES,
      targets: named.map(({ label, end }) => ({ space: request.space, address: label.address, length: end - label.address })),
    });
    // The rows whose own label matches, with what the emulator found.
    const rows = named.map(n => n.label.address).filter(a => a >= start && a < start + length);
    const found = [...new Set([...reply.addresses.map(Number), ...rows])].sort((a, b) => a - b);
    send({ matches: found.slice(0, MAX_MATCHES), progress: 1, done: true, truncated: reply.truncated || found.length > MAX_MATCHES });
  };

  const text = async (match: (line: string) => boolean) => {
    // Memory first, to skip the blocks with nothing in them (most of RAM in many games).
    const data = await readRange(request.space, start, length, p => send({ matches: [], progress: p * 0.1, done: false }), isCancelled);
    if (cancelled) { return; }
    const block = LINES * request.instructionSize;
    const blocks: number[] = [];
    for (let off = 0; off < length; off += block) {
      const end = Math.min(off + block, length);
      if (data.subarray(off, end).some(b => b !== 0)) { blocks.push(off); }
    }
    const found: number[] = [];
    let searched = 0;
    let truncated = false;
    const tasks = blocks.map(off => async () => {
      const reply = await cdp<{ instructions: Instruction[] }>('Code', 'Disassemble', {
        cpu: request.cpu, address: { space: request.space, address: start + off }, count: Math.min(LINES, (length - off) / request.instructionSize),
      });
      for (const i of reply.instructions) {
        if (match(lineText(i.address, request.label(i.address), `${i.mnemonic} ${i.operands}`.trim(), request.comment(i)))) { found.push(i.address); }
      }
      if (found.length > MAX_MATCHES) { truncated = true; }
      searched++;
      found.sort((a, b) => a - b);
      send({ matches: found.slice(0, MAX_MATCHES), progress: 0.1 + 0.9 * (searched / blocks.length), done: false });
    });
    await pool(tasks, () => cancelled || truncated);
    send({ matches: found.slice(0, MAX_MATCHES), progress: 1, done: true, truncated });
  };

  const query = request.query.trim();
  let job: Promise<void>;
  switch (request.mode) {
    case 'bytes': {
      const pattern = parseBytePattern(query);
      if (!pattern) { fail('Not a byte pattern: hex bytes, ?? for any.'); return () => {}; }
      job = memory(data => findPattern(data, pattern, MAX_MATCHES + 1).map(o => start + o));
      break;
    }
    case 'string': {
      const pattern = stringPattern(request.query);
      if (!pattern) { fail('Type a string to find.'); return () => {}; }
      job = memory(data => findPattern(data, pattern, MAX_MATCHES + 1).map(o => start + o));
      break;
    }
    case 'refs': {
      const target = Number.parseInt(query.replace(/^0x/i, ''), 16);
      if (!/^(0x)?[0-9a-f]{1,8}$/i.test(query) || Number.isNaN(target)) { fail('Not an address: hex, like 0x00100000.'); return () => {}; }
      job = memory(data => findRefs(data, start, target, MAX_MATCHES + 1));
      break;
    }
    default: {
      if (!query) { fail('Type something to find.'); return () => {}; }
      const matcher = textMatcher(request.mode, query);
      if (typeof matcher !== 'function') { fail(matcher.error); return () => {}; }
      job = request.serverSearch ? served(matcher) : text(matcher);
    }
  }
  send({ matches: [], progress: 0, done: false });
  job.catch((e: Error) => fail(e.message));
  return () => { cancelled = true; };
}
