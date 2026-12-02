// The Packet Viewer's packets: a live capture of the emulator's network adapter (Ps2Emulator's Network service,
// ps2debug.v1.Network, which the server proxies as "Network"), or a .pcap file. Kept here rather than in the editor
// so a capture goes on while its tab is hidden.

import { loadJson, saveJson } from '../../base/storage';
import { signal } from '../../base/signals';
import { getSetting } from '../../platform/configuration';
import { fs } from '../../platform/fileSystem';
import { fromBase64, toBase64 } from '../console/cdp';
import { cdpRemote, CdpError, status as targetStatus } from '../console/consoleService';
import { DEFAULT_PORTS, PortMap, dissect, type Dissection, type ServerPort } from './dissect';
import { readPcap, writePcap, type CapturedFrame } from './pcap';

export const PORTS_SETTING = 'network.serverPorts';
/** Packets kept at most: the oldest go first. */
const MAX_PACKETS = 100_000;
const POLL_MS = 250;

export interface Packet extends CapturedFrame {
  /** 1-based, in capture order. */
  no: number;
  dissection: Dissection;
}

/** The adapter as the emulator reports it (NetworkStatus). */
export interface AdapterStatus {
  attached: boolean;
  mac: string;
  ip: string;
  tx_packets: number;
  rx_packets: number;
  capturing: boolean;
  queued: number;
  dropped: number;
}

export type CaptureDirection = 'NET_BOTH' | 'NET_TX' | 'NET_RX';

export const packets = signal<Packet[]>([]);
export const capturing = signal(false);
export const adapter = signal<AdapterStatus | null>(null);
/** Why there is no capture (no emulator, no adapter, no Network service), or ''. */
export const problem = signal('');
/** The .pcap file shown, when the packets came from one. */
export const sourceFile = signal('');

/** A Medius RC4 session key the dissector tries on encrypted SCERT records. */
export interface SessionKey { name: string; hex: string }
const KEYS_STORAGE = 'network.sessionKeys';
export const sessionKeys = signal<SessionKey[]>(loadJson<SessionKey[]>(KEYS_STORAGE, []));

/** A key as typed: 64 bytes of hex (spaces and 0x prefixes allowed), or null. */
export function parseKey(text: string): Uint8Array | null {
  const clean = text.replace(/0x/gi, '').replace(/[\s,]/g, '');
  if (clean.length !== 128 || /[^0-9a-f]/i.test(clean)) { return null; }
  return Uint8Array.from({ length: 64 }, (_, i) => parseInt(clean.substr(i * 2, 2), 16));
}

function keyBytes(): Uint8Array[] {
  return sessionKeys().map(k => parseKey(k.hex)).filter((k): k is Uint8Array => !!k);
}

/** Replaces the session keys, and reads every packet again with them. */
export function setSessionKeys(keys: SessionKey[]): void {
  sessionKeys.set(keys);
  saveJson(KEYS_STORAGE, keys);
  redissect();
}

/** Dissects a frame as the viewer does (its ports and session keys). */
export function dissectFrame(frame: Uint8Array): Dissection {
  return dissect(frame, portMap(), keyBytes());
}

let pollTimer: ReturnType<typeof setTimeout> | null = null;
let next = 1;

/** The server ports from `network.serverPorts` ({"MAS": 10078, ...}), over the defaults. */
export function portMap(): PortMap {
  const custom = getSetting<Record<string, unknown>>(PORTS_SETTING) ?? {};
  const ports: ServerPort[] = DEFAULT_PORTS.map(p => {
    const v = Number(custom[p.name]);
    return Number.isInteger(v) && v > 0 && v < 65536 ? { ...p, port: v } : p;
  });
  return new PortMap(ports);
}

function add(frames: CapturedFrame[]): void {
  if (!frames.length) { return; }
  const ports = portMap();
  const keys = keyBytes();
  const added = frames.map(f => ({ ...f, no: next++, dissection: dissect(f.data, ports, keys) }));
  const all = packets().concat(added);
  packets.set(all.length > MAX_PACKETS ? all.slice(all.length - MAX_PACKETS) : all);
}

/** Dissects every packet again (after the server ports or session keys changed). */
export function redissect(): void {
  const ports = portMap();
  const keys = keyBytes();
  packets.set(packets().map(p => ({ ...p, dissection: dissect(p.data, ports, keys) })));
}

/** Puts a frame on the adapter's wire: 'rx' as if the PS2 received it, 'tx' out from the PS2. False when refused. */
export async function inject(frame: Uint8Array, direction: 'rx' | 'tx'): Promise<boolean> {
  const reply = await cdpRemote<{ accepted: boolean }>('Network', 'Inject', { direction: direction === 'rx' ? 'NET_RX' : 'NET_TX', frame: toBase64(frame) })
    .catch(err => { throw new Error(explain(err)); });
  return reply.accepted;
}

function explain(err: unknown): string {
  if (err instanceof CdpError && err.unimplemented) { return 'This emulator has no network capture (it serves no ps2debug.v1.Network).'; }
  return err instanceof Error ? err.message : String(err);
}

/** Asks the emulator how its adapter is. */
export async function refreshStatus(): Promise<void> {
  if (targetStatus().state !== 'connected') {
    adapter.set(null);
    problem.set('Start or attach to Ps2Emulator to capture its network traffic.');
    return;
  }
  try {
    const s = await cdpRemote<AdapterStatus>('Network', 'Status');
    adapter.set(s);
    problem.set(s.attached ? '' : 'The emulator has no network adapter attached: add one in Console Setup (expansion bay), or start Ps2Emulator with --network.');
    if (capturing() && !s.capturing) { capturing.set(false); }
  } catch (err) {
    adapter.set(null);
    problem.set(explain(err));
  }
}

/** Starts capturing frames going `direction`. */
export async function startCapture(direction: CaptureDirection): Promise<void> {
  const s = await cdpRemote<AdapterStatus>('Network', 'SetCapture', { enable: true, direction, max_queue: 10_000 }).catch(err => { throw new Error(explain(err)); });
  adapter.set(s);
  if (sourceFile()) { clearPackets(); }
  capturing.set(true);
  schedulePoll();
}

export async function stopCapture(): Promise<void> {
  capturing.set(false);
  if (pollTimer) { clearTimeout(pollTimer); pollTimer = null; }
  // Whatever arrived before stopping, then stop (stopping empties the emulator's queue).
  await poll().catch(() => {});
  const s = await cdpRemote<AdapterStatus>('Network', 'SetCapture', { enable: false }).catch(() => null);
  if (s) { adapter.set(s); }
}

/** Which frames the emulator keeps: every frame, a protocol, a port, or an address. */
export async function setFilter(filter: { protocol: string } | { port: number } | { ip: string } | null): Promise<void> {
  await cdpRemote('Network', 'SetFilter', filter ?? {}).catch(err => { throw new Error(explain(err)); });
}

async function poll(): Promise<void> {
  const reply = await cdpRemote<{ frames: Array<{ direction: string; timestamp_us: number; data: string }> }>('Network', 'TakeCaptured', { max: 1000 });
  add(reply.frames.map(f => ({ direction: f.direction === 'NET_RX' ? 'rx' : 'tx', timestampUs: f.timestamp_us, data: fromBase64(f.data) })));
}

function schedulePoll(): void {
  if (pollTimer) { clearTimeout(pollTimer); }
  pollTimer = setTimeout(async () => {
    pollTimer = null;
    if (!capturing()) { return; }
    try {
      await poll();
    } catch (err) {
      capturing.set(false);
      problem.set(`The capture stopped: ${explain(err)}`);
      return;
    }
    schedulePoll();
  }, POLL_MS);
}

export function clearPackets(): void {
  packets.set([]);
  sourceFile.set('');
  next = 1;
}

/** Shows a .pcap file's packets (in place of what is shown). */
export async function openPcap(path: string): Promise<number> {
  const { bytes } = await fs.read(path);
  const frames = readPcap(bytes, portMap().ports());
  if (capturing()) { await stopCapture(); }
  clearPackets();
  add(frames);
  sourceFile.set(path);
  return frames.length;
}

/** Saves these packets as a .pcap file. */
export async function savePcap(path: string, which: Packet[]): Promise<void> {
  await fs.write(path, writePcap(which), { create: true });
}
