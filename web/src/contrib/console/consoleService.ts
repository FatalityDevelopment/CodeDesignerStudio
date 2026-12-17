// The workbench's side of the emulator connection (server/src/console): its status, the target's description
// (Target.Describe), events as they happen, CDP calls through the server, and launching from launch
// configurations. Everything is console-neutral: what a console has comes from Describe.

import { computed, effect, signal } from '../../base/signals';
import { configurationNodes, getSetting, isModified } from '../../platform/configuration';
import { contributedLaunchConfigurations, fillEmulatorPaths } from '../../platform/consoles';
import { showFileDialog } from '../../platform/fileDialog';
import { appendToChannel } from '../../platform/output';
import { workspaceFolder } from '../files/workspace';
import type { Cpu, MemorySpace, Module, TargetDescription } from './cdp';
import { fetchHardwareMaps, hardwareMapsFor, withHardwareMaps } from './hardwareMap';

export type TargetState = 'idle' | 'launching' | 'connected' | 'exited' | 'error';

export interface TargetStatus {
  state: TargetState;
  name?: string;
  address?: string;
  pid?: number;
  hello?: { emulator_name?: string; emulator_version?: string; protocol_version?: string; services?: string[] };
  error?: string;
  launched: boolean;
}

export interface LaunchConfig {
  name: string;
  /**
   * Placeholders: ${emulator:<id>}, ${config:<setting>}, ${configFlag:<setting>:<flag>} (a whole argument: the flag
   * when the setting is on), ${settingsFile:<section>[:<setting>]} (a whole argument: a file of that settings
   * section's values, as JSON; with a setting, only while it is on), ${pickFile:<title>}, ${workspaceFolder}, and
   * ${portFile} (left for the server). ${onlineServer:...} is the native build's and gives nothing here.
   */
  program: string;
  args: string[];
  cwd?: string;
  /** The console it runs (a pack's configurations carry their pack's). */
  console?: string;
  /** Files the server writes for `${file:<name>}` arguments (filled in by resolveConfig). */
  files?: Record<string, string>;
}

/**
 * A settings section's values as the JSON an emulator reads: each `<section>.<name>` setting as `name`. Empty text
 * and empty lists are left out, so the emulator's own defaults apply, unless the setting's default is not empty:
 * then the user emptied it on purpose ("Empty: no patch check"), and the emulator gets the empty value.
 */
export function sectionSettingsJson(section: string): string {
  const values: Record<string, unknown> = {};
  const isEmpty = (v: unknown) => v === '' || v === undefined || v === null || (Array.isArray(v) && !v.length);
  for (const node of configurationNodes()) {
    for (const [key, schema] of Object.entries(node.properties)) {
      if (!key.startsWith(`${section}.`)) { continue; }
      const value = getSetting<unknown>(key);
      if (value === undefined || value === null) { continue; }
      if (isEmpty(value) && isEmpty(schema.default)) { continue; }
      values[key.slice(section.length + 1)] = value;
    }
  }
  return JSON.stringify(values, null, 2);
}

export const OUTPUT_CHANNEL = 'Emulator';

/** Lines not yet matched, per source, at most (the oldest are forgotten). */
const UNMATCHED_LINES = 500;
type OutputSource = 'process' | 'console';
const unmatched: Record<OutputSource, Map<string, number>> = { process: new Map(), console: new Map() };
/** The console text after its last newline: the start of a line still arriving. */
let consoleCarry = '';

/**
 * Adds a line of emulator output once. The game's console text reaches Studio twice when it launched the emulator:
 * in the process's own output (Ps2Emulator prints it) and as CDP console events. A line the other source has just
 * given is that same line again and is left out; a line only one source gives (an attached emulator, the emulator's
 * own messages) shows as it comes.
 */
export function appendOutputLine(source: OutputSource, line: string): void {
  const other = unmatched[source === 'process' ? 'console' : 'process'];
  const pending = other.get(line);
  if (pending) {
    if (pending > 1) { other.set(line, pending - 1); } else { other.delete(line); }
    return;
  }
  const mine = unmatched[source];
  if (mine.size >= UNMATCHED_LINES) { mine.delete(mine.keys().next().value!); }
  mine.set(line, (mine.get(line) ?? 0) + 1);
  appendToChannel(OUTPUT_CHANNEL, line);
}

export const status = signal<TargetStatus>({ state: 'idle', launched: false });
/** What the target describes, as it sent it. */
const described = signal<TargetDescription | null>(null);
/**
 * CPUs and memory spaces Studio serves itself (memory dumps, memoryDump.ts): listed with the target's, and their CDP
 * calls answered by `local` instead of the emulator, so every view works on them as on live memory.
 */
export const virtualTarget = signal<{ cpus: Cpu[]; spaces: MemorySpace[]; local: LocalCdp | null; labelSpaces?: Record<string, string> }>({ cpus: [], spaces: [], local: null });
/**
 * The CPUs of the machine itself: `cpus` without the virtual ones memory dumps add. The Run view lists these: dumps
 * are files, opened in Disassembly and Memory, not part of the console or game running.
 */
export function machineCpus(cpus: Cpu[], virtual: Cpu[] = virtualTarget().cpus): Cpu[] {
  const dumpIds = new Set(virtual.map(c => c.id));
  return cpus.filter(c => !dumpIds.has(c.id));
}
/** Answers a CDP call for a virtual CPU or space, or returns undefined when the call is not for one. */
export type LocalCdp = (service: string, method: string, request: any) => Promise<unknown> | undefined;

/** What the target describes, with registers from the console's pack where the emulator listed none, and the
 *  virtual CPUs and spaces (dumps); with no emulator connected, the virtual ones alone. */
export const description = computed(() => {
  const d = described();
  const v = virtualTarget();
  const live = d && withHardwareMaps(d, hardwareMapsFor(d.system.id));
  if (!v.cpus.length && !v.spaces.length) { return live; }
  const base: TargetDescription = live ?? {
    system: { id: 'dumps', name: 'Memory dumps', manufacturer: '', variant: '' }, game: null, cpus: [], spaces: [], screens: [],
    input_ports: [], storage: [], expansions: [], cheat_formats: [], capabilities: [], settings_schema_json: '', extensions: [], revision: 0,
  };
  return {
    ...base,
    cpus: [...base.cpus, ...v.cpus],
    spaces: [...base.spaces, ...v.spaces],
    capabilities: [...new Set([...base.capabilities, 'code.disassemble'])],
  };
});
/** Whether a target or memory dump can be shown: views that read memory and code work when this holds. */
export const hasTarget = computed(() => !!description());
/** Whether the target is paused, and where (from Session events and calls). */
export const paused = signal<{ reason: string; pcs: Record<string, number>; cpu?: string } | null>(null);
/** Bumped on every pause, so views refresh what they show. */
export const pauseCount = signal(0);
/** The target's loaded modules (when it has the "modules" capability), in load order. */
export const modules = signal<Module[]>([]);

/** A CDP call through the server. Bytes are base64 strings both ways. */
export async function cdp<T = any>(service: string, method: string, request: unknown = {}): Promise<T> {
  const local = virtualTarget().local?.(service, method, request);
  if (local) { return local as Promise<T>; }
  return cdpRemote<T>(service, method, request);
}

/** A CDP call to the emulator itself, never answered by Studio (memory dumps' calls go to `cdp`). */
export async function cdpRemote<T = any>(service: string, method: string, request: unknown = {}): Promise<T> {
  const res = await fetch('/api/console/call', { method: 'POST', body: JSON.stringify({ service, method, request }) });
  const body = await res.json().catch(() => ({ error: `${service}.${method} failed (${res.status})` }));
  if (!res.ok) { throw new CdpError(body.error ?? `${service}.${method} failed`, body.code); }
  return body as T;
}

/**
 * A large range of an emulator's memory in one request, as raw bytes (unreadable bytes are zero): the server reads it
 * in parallel chunks and sends it unencoded, far faster than Memory.Read a megabyte at a time over JSON. Null for a
 * memory dump's space (Studio reads those itself) or when the server has no bulk read; callers then read in chunks.
 */
export async function readMemoryBulk(space: string, address: number, length: number): Promise<Uint8Array | null> {
  if (virtualTarget().spaces.some(s => s.id === space)) { return null; }
  const res = await fetch('/api/console/read', { method: 'POST', body: JSON.stringify({ space, address, length }) });
  if (res.status === 404) { return null; }
  if (!res.ok) {
    const body = await res.json().catch(() => ({ error: `Reading memory failed (${res.status})` }));
    throw new CdpError(body.error ?? 'Reading memory failed', body.code);
  }
  return new Uint8Array(await res.arrayBuffer());
}

/** A CDP server stream read to its end (Trace.Records), at most `limit` messages. */
export async function cdpCollect<T = any>(service: string, method: string, request: unknown = {}, limit?: number): Promise<T[]> {
  const res = await fetch('/api/console/collect', { method: 'POST', body: JSON.stringify({ service, method, request, limit }) });
  const body = await res.json().catch(() => ({ error: `${service}.${method} failed (${res.status})` }));
  if (!res.ok) { throw new CdpError(body.error ?? `${service}.${method} failed`, body.code); }
  return body.items as T[];
}

export class CdpError extends Error {
  readonly code?: number;
  constructor(message: string, code?: number) {
    super(message);
    this.code = code;
  }
  /** The emulator does not have this feature. */
  get unimplemented(): boolean { return this.code === 12; }
}

export function hasCapability(capability: string, cpu?: string): boolean {
  const d = description();
  if (!d || !d.capabilities.includes(capability)) { return false; }
  if (!cpu) { return true; }
  const c = d.cpus.find(x => x.id === cpu);
  return !!c && (c.capabilities.length === 0 || c.capabilities.includes(capability));
}

async function post(path: string, body?: unknown): Promise<TargetStatus> {
  const res = await fetch(path, { method: 'POST', body: body === undefined ? undefined : JSON.stringify(body) });
  const reply = await res.json();
  if (!res.ok) { throw new Error(reply.error ?? 'The request failed.'); }
  return reply as TargetStatus;
}

export async function refreshDescription(): Promise<void> {
  if (status().state !== 'connected') { described.set(null); return; }
  try {
    const d = await cdp<TargetDescription>('Target', 'Describe');
    await fetchHardwareMaps(d.system.id);
    described.set(d);
    void refreshModules();
  }
  catch (err) { appendToChannel(OUTPUT_CHANNEL, `Describe failed: ${(err as Error).message}`); }
}

let modulesTimer: ReturnType<typeof setTimeout> | undefined;
/** Every module listed this session, by id: names for trace records made in modules since unloaded. */
const seenModules = new Map<string, string>();

/** A module's name by its id, while it is loaded or after it unloads (when it was listed while loaded). */
export function moduleName(id: string): string | undefined {
  return seenModules.get(id);
}

/** Reads the module list again (soon, once, when several modules load together). */
export function refreshModules(delay = 0): Promise<void> {
  clearTimeout(modulesTimer);
  return new Promise(done => {
    modulesTimer = setTimeout(async () => {
      if (!hasCapability('modules')) { modules.set([]); done(); return; }
      try {
        const list = (await cdp<{ modules: Module[] }>('Modules', 'List', {})).modules;
        for (const m of list) { seenModules.set(m.id, m.name); }
        modules.set(list);
      }
      catch (err) { appendToChannel(OUTPUT_CHANNEL, `Modules.List failed: ${(err as Error).message}`); }
      done();
    }, delay);
  });
}

/**
 * Reads the run state. `isNewPause` counts it as a pause the views refresh for; an event's pause already
 * counted itself (counting twice would make every register look unchanged).
 */
async function refreshPause(isNewPause = true): Promise<void> {
  try {
    const s = await cdp<{ state: string; pause?: { reason: string; pcs: Record<string, number>; cpu: string } }>('Session', 'Status');
    paused.set(s.state === 'RUN_STATE_PAUSED' ? { reason: s.pause?.reason ?? '', pcs: s.pause?.pcs ?? {}, cpu: s.pause?.cpu } : null);
    if (isNewPause) { pauseCount.update(n => n + 1); }
  } catch { /* the next event says */ }
}

let socket: WebSocket | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;

function onStatus(next: TargetStatus): void {
  const before = status();
  status.set(next);
  if (next.state === 'connected' && (before.state !== 'connected' || before.address !== next.address)) {
    void refreshDescription();
    void refreshPause();
  }
  if (next.state !== 'connected') { described.set(null); paused.set(null); modules.set([]); }
}

/** A line of the emulator's online servers' log (ps2debug.v1.OnlineLogLine). */
export interface OnlineLogLine { time_ms: number; level: string; server: string; text: string }
const onlineListeners = new Set<(line: OnlineLogLine) => void>();

/** Calls `listener` with each line of the online servers' log, from its start on each connection. */
export function onOnlineLog(listener: (line: OnlineLogLine) => void): () => void {
  onlineListeners.add(listener);
  return () => onlineListeners.delete(listener);
}

/** Follows the connection over the events socket, reconnecting if the server restarts. */
let followingMaps = false;

export function followConsole(): void {
  if (!followingMaps) {
    followingMaps = true;
    // A pack enabled while a target is connected brings its map in then.
    effect(() => { const d = described(); if (d) { void fetchHardwareMaps(d.system.id); } });
  }
  if (socket) { return; }
  const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/console/events`);
  socket = ws;
  ws.onmessage = e => {
    const message = JSON.parse(String(e.data));
    if (message.type === 'status') { onStatus(message.status); }
    else if (message.type === 'output') { for (const line of message.lines as string[]) { appendOutputLine('process', line); } }
    else if (message.type === 'event') { onEvent(message.event); }
    else if (message.type === 'online') { for (const l of [...onlineListeners]) { l(message.line as OnlineLogLine); } }
  };
  ws.onclose = () => {
    socket = null;
    clearTimeout(retry);
    retry = setTimeout(followConsole, 2000);
  };
}

function onEvent(event: { kind?: string; paused?: { reason: string; pcs: Record<string, number>; cpu: string }; resumed?: unknown; console?: { source: string; text: string }; description_changed?: unknown }): void {
  switch (event.kind) {
    case 'paused':
      paused.set({ reason: event.paused!.reason, pcs: event.paused!.pcs, cpu: event.paused!.cpu });
      pauseCount.update(n => n + 1);
      // The event names the CPU that paused; the status has every CPU's program counter.
      void refreshPause(false).then(() => {
        const p = paused();
        if (p) { paused.set({ ...p, reason: event.paused!.reason, cpu: event.paused!.cpu || p.cpu }); }
      });
      break;
    case 'resumed':
      paused.set(null);
      break;
    case 'module':
      void refreshModules(250);
      break;
    case 'console':
      // Console text arrives in pieces; each piece's lines are added (a final newline makes no empty line).
      // A piece can end mid-line: the rest of that line waits for its newline.
      consoleCarry += event.console!.text;
      {
        const lines = consoleCarry.split(/\r?\n/);
        consoleCarry = lines.pop() ?? '';
        for (const line of lines) { if (line) { appendOutputLine('console', line); } }
      }
      break;
    case 'description_changed':
      void refreshDescription();
      break;
  }
}

/** Where input comes from: the keyboard and gamepads (the game view), or the virtual controller's clicks. */
export type InputSource = 'devices' | 'virtual';

const deviceInput = new Map<string, Record<string, number>>();
const virtualInput = new Map<string, Record<string, number>>();
/** What each port was last sent: devices and virtual controller together, for showing on the controller. */
export const portInput = signal<Record<string, Record<string, number>>>({});

/**
 * Sends controller input for a port (control id to value). The emulator takes a port's whole state at once, so each
 * source's state is kept and the two are sent together: the virtual controller lists only the controls it presses or
 * moves, which win over the devices'.
 */
export function sendInput(port: string, controls: Record<string, number>, source: InputSource = 'devices'): void {
  (source === 'devices' ? deviceInput : virtualInput).set(port, controls);
  pushInput(port);
}

/** A pointer control's state (a touch screen's pen): where, in the screen's pixels, and whether it is down. */
export interface PointerState { screen: string; x: number; y: number; pressed: boolean }

const pointerInput = new Map<string, Record<string, PointerState>>();

/** Sets or (null) lifts a pointer control of a port, sent with its buttons (a state without it lifts the pen). */
export function sendPointer(port: string, control: string, pointer: PointerState | null): void {
  const pointers = { ...pointerInput.get(port) };
  if (pointer) { pointers[control] = pointer; } else { delete pointers[control]; }
  pointerInput.set(port, pointers);
  pushInput(port);
}

function pushInput(port: string): void {
  const merged = { ...deviceInput.get(port), ...virtualInput.get(port) };
  portInput.update(all => ({ ...all, [port]: merged }));
  const pointers = pointerInput.get(port) ?? {};
  if (socket?.readyState === WebSocket.OPEN) { socket.send(JSON.stringify({ type: 'input', port, controls: merged, pointers })); }
}

/**
 * Resolves a launch configuration's placeholders: settings, the workspace folder, and files picked in the file
 * dialog. Undefined when a pick is cancelled.
 */
export async function resolveConfig(config: LaunchConfig): Promise<LaunchConfig | undefined> {
  const picked = new Map<string, string>();
  const resolve = async (text: string): Promise<string | undefined> => {
    let out = fillEmulatorPaths(text.replace(/\$\{workspaceFolder\}/g, workspaceFolder() ?? ''));
    out = out.replace(/\$\{config:([\w.-]+)\}/g, (_, key: string) => String(getSetting(key) ?? ''));
    for (const match of [...out.matchAll(/\$\{pickFile:([^}]*)\}/g)]) {
      const title = match[1];
      if (!picked.has(title)) {
        const path = await showFileDialog({ title, key: `launch:${title}` });
        if (!path) { return undefined; }
        picked.set(title, path);
      }
      out = out.replace(match[0], picked.get(title)!);
    }
    return out;
  };
  const program = await resolve(config.program);
  if (program === undefined) { return undefined; }
  const args: string[] = [];
  const files: Record<string, string> = {};
  for (const a of config.args) {
    // ${onlineServer:<service>:<flag>[:<setting>]}: the native build's server that Studio runs; the web build runs
    // none, so nothing (the emulator keeps its own, by the setting).
    if (/^\$\{onlineServer:[^}]+\}$/.test(a)) { continue; }
    // ${configFlag:<setting>:<flag>}: the flag when the setting is on (a checkbox such as Ps2Emulator: Network), else nothing.
    const flag = /^\$\{configFlag:([\w.-]+):([^}]+)\}$/.exec(a);
    if (flag) { if (getSetting(flag[1])) { args.push(flag[2]); } continue; }
    // ${settingsFile:<section>[:<setting>]}: a file of the section's settings, which the server writes (the online
    // servers'); with a setting that is off, nothing, and the flag before it goes too.
    const section = /^\$\{settingsFile:([\w-]+)(?::([\w.-]+))?\}$/.exec(a);
    if (section) {
      if (section[2] && !getSetting(section[2])) {
        if (args.length && args[args.length - 1].startsWith('--')) { args.pop(); }
        continue;
      }
      files[section[1]] = sectionSettingsJson(section[1]);
      args.push(`\${file:${section[1]}}`);
      continue;
    }
    const r = await resolve(a);
    if (r === undefined) { return undefined; }
    // An argument left empty by an unset setting is dropped, with its flag (a bare "--nvram").
    if (r === '' && args.length && args[args.length - 1].startsWith('--')) { args.pop(); continue; }
    if (r !== '') { args.push(r); }
  }
  const cwd = config.cwd ? await resolve(config.cwd) : undefined;
  return Object.keys(files).length ? { name: config.name, program, args, cwd, files } : { name: config.name, program, args, cwd };
}

export async function launch(config: LaunchConfig): Promise<TargetStatus> {
  const resolved = await resolveConfig(config);
  if (!resolved) { return status(); }
  if (!resolved.program) { throw new Error(`"${config.name}" has no program: set its path in Settings.`); }
  const next = await post('/api/console/launch', resolved);
  onStatus(next);
  return next;
}

/** Where the emulator's tools (`ps2 mcp --attach`) reach it: the emulator Studio is connected to (a launched one
 *  listens on a port of its own choosing), else the ps2Emulator.debugServer setting. */
export function debugServerAddress(): string {
  const s = status();
  return s.state === 'connected' && s.address ? s.address : getSetting<string>('ps2Emulator.debugServer');
}

/** The emulator Studio is connected to: where it listens and the name its Hello gave (null when not connected). */
export function connectedEmulator(): { address?: string; emulator?: string } | null {
  const s = status();
  return s.state === 'connected' ? { address: s.address, emulator: s.hello?.emulator_name } : null;
}

export async function attach(address: string): Promise<TargetStatus> {
  const next = await post('/api/console/attach', { address });
  onStatus(next);
  return next;
}

export async function stop(): Promise<void> {
  onStatus(await post('/api/console/stop'));
}

/**
 * The user's launch configurations, or (until they write their own) the ones the console packs bring. With a
 * console, only those for it (and the ones that name no console).
 */
export function launchConfigurations(consoleId?: string): LaunchConfig[] {
  const list = isModified('console.launchConfigurations') ? getSetting<unknown>('console.launchConfigurations') : contributedLaunchConfigurations();
  return Array.isArray(list)
    ? list.filter((c): c is LaunchConfig => !!c && typeof c === 'object' && typeof (c as LaunchConfig).name === 'string' && typeof (c as LaunchConfig).program === 'string')
      .filter(c => !consoleId || !c.console || c.console === consoleId)
      .map(c => ({ ...c, args: Array.isArray(c.args) ? c.args.filter((a): a is string => typeof a === 'string') : [] }))
    : [];
}

/** A launch configuration's program as far as it is known without asking: emulator paths and settings filled in. */
export function launchProgram(config: LaunchConfig): string {
  return fillEmulatorPaths(config.program).replace(/\$\{config:([\w.-]+)\}/g, (_, key: string) => String(getSetting(key) ?? ''));
}
