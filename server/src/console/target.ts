// The connection to one emulator over the Console Debug Protocol (CDP, proto/consoledbg/v1, a copy of the
// console-debug-protocol repository's): launching it (with a port file, so it picks a free port and says
// which) or attaching to one already running, calling its services, and streaming its events and frames.
// Studio drives one target at a time.

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import grpc from '@grpc/grpc-js';
import protoLoader from '@grpc/proto-loader';

const PROTO_ROOT = fileURLToPath(new URL('../../proto', import.meta.url));
const FILES = ['common', 'target', 'session', 'debug', 'media', 'devices', 'analysis'].map(f => `consoledbg/v1/${f}.proto`);
/**
 * Console-specific services an emulator lists in Describe's `extensions`, served on the CDP port: the name the
 * proxy knows each by, and its proto. Ps2Emulator's network adapter capture is the only one so far.
 */
const EXTENSIONS = {
  Network: { file: 'ps2debug/v1/network.proto', pkg: ['ps2debug', 'v1'] },
  Online: { file: 'ps2debug/v1/online.proto', pkg: ['ps2debug', 'v1'] },
} as const;

/** The services a client may call through the proxy. */
export const SERVICES = [
  'Target', 'Session', 'Execution', 'Breakpoints', 'Memory', 'Registers', 'Code', 'Media', 'Input', 'State',
  'Storage', 'Expansions', 'Settings', 'Cheats', 'Search', 'Snapshots', 'Symbols', 'Modules', 'Threads', 'Trace',
  ...(Object.keys(EXTENSIONS) as Array<keyof typeof EXTENSIONS>),
] as const;
export type ServiceName = typeof SERVICES[number];

type Client = grpc.Client & Record<string, (...args: unknown[]) => unknown>;
type Clients = Record<ServiceName, Client>;

function load(bytes: typeof String | typeof Buffer): Record<string, grpc.ServiceClientConstructor> {
  const extensions = Object.values(EXTENSIONS);
  const definition = protoLoader.loadSync([...FILES, ...extensions.map(e => e.file)], {
    includeDirs: [PROTO_ROOT], keepCase: true, longs: Number, enums: String, defaults: true, oneofs: true, bytes,
  });
  const root = grpc.loadPackageDefinition(definition) as unknown as Record<string, Record<string, Record<string, grpc.ServiceClientConstructor>>>;
  const services = { ...root.consoledbg.v1 };
  for (const [name, e] of Object.entries(EXTENSIONS)) { services[name] = root[e.pkg[0]][e.pkg[1]][name]; }
  return services;
}

// JSON calls get bytes as base64; frames keep them as buffers.
const jsonPackage = load(String);
const binaryPackage = load(Buffer);

const OPTIONS = { 'grpc.max_receive_message_length': 64 << 20, 'grpc.max_send_message_length': 64 << 20 };

function clients(pkg: Record<string, grpc.ServiceClientConstructor>, address: string): Clients {
  const credentials = grpc.credentials.createInsecure();
  return Object.fromEntries(SERVICES.map(name => [name, new pkg[name](address, credentials, OPTIONS)])) as unknown as Clients;
}

export interface LaunchConfig {
  name: string;
  program: string;
  /** Arguments; `${portFile}` becomes the file the emulator writes its port to, and `${file:<name>}` a file holding
   *  `files[name]` (the online servers' settings). */
  args: string[];
  cwd?: string;
  /** Contents of the files `${file:<name>}` arguments name. */
  files?: Record<string, string>;
}

export type TargetState = 'idle' | 'launching' | 'connected' | 'exited' | 'error';

export interface TargetStatus {
  state: TargetState;
  /** The launch configuration's name, or "attached". */
  name?: string;
  address?: string;
  pid?: number;
  /** Target.Hello's reply. */
  hello?: Record<string, unknown>;
  error?: string;
  /** Whether Studio started the emulator (and stops it). */
  launched: boolean;
}

/** Lines of emulator output kept for late viewers. */
const OUTPUT_LINES = 500;
const PORT_FILE_WAIT_MS = 30_000;

/** A gRPC error as a message a person can read. */
export function describeError(error: unknown): string {
  const e = error as { code?: number; details?: string; message?: string };
  if (typeof e?.code === 'number') { return `${grpc.status[e.code] ?? e.code}: ${e.details || e.message}`; }
  return e?.message ?? String(error);
}

export function statusCode(error: unknown): number | undefined {
  return (error as { code?: number })?.code;
}

/** Replaces `${portFile}`, and each `${file:<name>}` with the path in `files`, in launch arguments. */
export function launchArgs(args: string[], portFile: string, files: Record<string, string> = {}): string[] {
  return args.map(a => a.split('${portFile}').join(portFile).replace(/\$\{file:([\w.-]+)\}/g, (all, name: string) => files[name] ?? all));
}

/** Writes each launch file to a temporary file of its own; their paths by name. */
export function writeLaunchFiles(files: Record<string, string> | undefined, stem: string): Record<string, string> {
  const paths: Record<string, string> = {};
  for (const [name, contents] of Object.entries(files ?? {})) {
    const path = join(tmpdir(), `${stem}-${name.replace(/[^\w.-]/g, '_')}`);
    writeFileSync(path, contents);
    paths[name] = path;
  }
  return paths;
}

class Target {
  status: TargetStatus = { state: 'idle', launched: false };
  /** The program of the last emulator launched (its CDS compiler serves the bridge's COMPILECDS). */
  program: string | null = null;
  private json: Clients | null = null;
  private binary: Clients | null = null;
  private process: ChildProcess | null = null;
  private portFile: string | null = null;
  readonly output: string[] = [];
  private readonly statusListeners = new Set<(status: TargetStatus) => void>();
  private readonly outputListeners = new Set<(line: string) => void>();
  /** Bumped by each launch, attach or stop, so a stale launch's late steps are ignored. */
  private generation = 0;

  onStatus(listener: (status: TargetStatus) => void): () => void {
    this.statusListeners.add(listener);
    return () => this.statusListeners.delete(listener);
  }

  onOutput(listener: (line: string) => void): () => void {
    this.outputListeners.add(listener);
    return () => this.outputListeners.delete(listener);
  }

  private setStatus(status: TargetStatus): void {
    this.status = status;
    for (const l of [...this.statusListeners]) { l(status); }
  }

  private addOutput(text: string): void {
    for (const line of text.split(/\r?\n/)) {
      if (!line) { continue; }
      this.output.push(line);
      if (this.output.length > OUTPUT_LINES) { this.output.shift(); }
      for (const l of [...this.outputListeners]) { l(line); }
    }
  }

  /** Starts an emulator and connects once it reports its port. */
  async launch(config: LaunchConfig): Promise<TargetStatus> {
    this.stop();
    this.program = config.program;
    const generation = ++this.generation;
    const portFile = join(tmpdir(), `cds-cdp-${process.pid}-${Date.now().toString(36)}.json`);
    this.portFile = portFile;
    this.output.length = 0;
    this.addOutput(`> ${config.program} ${config.args.join(' ')}`);
    let child: ChildProcess;
    try {
      const files = writeLaunchFiles(config.files, `cds-launch-${process.pid}-${Date.now().toString(36)}`);
      child = spawn(config.program, launchArgs(config.args, portFile, files), { cwd: config.cwd || undefined, windowsHide: true });
    } catch (error) {
      this.setStatus({ state: 'error', name: config.name, error: describeError(error), launched: false });
      return this.status;
    }
    this.process = child;
    child.stdout?.setEncoding('utf8');
    child.stderr?.setEncoding('utf8');
    child.stdout?.on('data', (text: string) => this.addOutput(text));
    child.stderr?.on('data', (text: string) => this.addOutput(text));
    child.on('error', error => {
      if (generation !== this.generation) { return; }
      this.setStatus({ state: 'error', name: config.name, error: `${config.program}: ${error.message}`, launched: true });
    });
    child.on('exit', code => {
      if (generation !== this.generation) { return; }
      this.addOutput(`(exited with code ${code})`);
      this.dropClients();
      this.process = null;
      this.setStatus({ state: 'exited', name: config.name, error: code ? `The emulator exited with code ${code}.` : undefined, launched: true });
    });
    this.setStatus({ state: 'launching', name: config.name, pid: child.pid, launched: true });

    const deadline = Date.now() + PORT_FILE_WAIT_MS;
    while (Date.now() < deadline && generation === this.generation && this.process === child) {
      const port = readPort(portFile);
      if (port) { return this.connect(`127.0.0.1:${port}`, config.name, true, generation); }
      await new Promise(resolve => setTimeout(resolve, 200));
    }
    if (generation === this.generation && this.process === child) {
      this.setStatus({ state: 'error', name: config.name, pid: child.pid, error: 'The emulator did not report a debug port within 30 seconds (does the configuration pass ${portFile}?).', launched: true });
    }
    return this.status;
  }

  /** Connects to an emulator already running at `address` (host:port). */
  async attach(address: string): Promise<TargetStatus> {
    this.stop();
    const generation = ++this.generation;
    return this.connect(address, 'attached', false, generation);
  }

  private async connect(address: string, name: string, launched: boolean, generation: number): Promise<TargetStatus> {
    const json = clients(jsonPackage, address);
    try {
      const hello = await call(json.Target, 'Hello', { client: 'Code Designer Studio', protocol_versions: ['1.0'] }, 10_000);
      if (generation !== this.generation) { closeAll(json); return this.status; }
      this.json = json;
      this.binary = clients(binaryPackage, address);
      this.setStatus({ state: 'connected', name, address, pid: this.process?.pid, hello: hello as Record<string, unknown>, launched });
    } catch (error) {
      closeAll(json);
      if (generation === this.generation) {
        this.setStatus({ state: 'error', name, address, error: `Could not connect to ${address}: ${describeError(error)}`, launched });
      }
    }
    return this.status;
  }

  /** Stops a launched emulator, or detaches from an attached one. */
  /**
   * Stops a launched emulator after asking it to save its media (memory cards, cartridge saves): ending the
   * process skips the saving it does on a normal exit. Emulators without Storage just stop.
   */
  async shutdown(): Promise<void> {
    if (this.json && this.status.launched) {
      await call(this.json.Storage, 'Flush', {}, 5000).catch(() => {});
    }
    this.stop();
  }

  stop(): void {
    this.generation++;
    this.dropClients();
    if (this.process) {
      this.process.kill();
      this.process = null;
    }
    if (this.portFile) { rmSync(this.portFile, { force: true }); this.portFile = null; }
    if (this.status.state !== 'idle') { this.setStatus({ state: 'idle', launched: false }); }
  }

  private dropClients(): void {
    if (this.json) { closeAll(this.json); }
    if (this.binary) { closeAll(this.binary); }
    this.json = null;
    this.binary = null;
  }

  /** A unary call on the connected target, with bytes as base64. */
  call(service: ServiceName, method: string, request: unknown, timeoutMs = 30_000): Promise<unknown> {
    if (!this.json) { return Promise.reject(new Error('No emulator is connected.')); }
    return call(this.json[service], method, request, timeoutMs);
  }

  /** A unary call on the connected target, with bytes as buffers. */
  callBinary(service: ServiceName, method: string, request: unknown, timeoutMs = 30_000): Promise<unknown> {
    if (!this.binary) { return Promise.reject(new Error('No emulator is connected.')); }
    return call(this.binary[service], method, request, timeoutMs);
  }

  /**
   * A server stream read to its end (Trace.Records): its messages, bytes as base64, at most `limit` (the stream is
   * cancelled there).
   */
  collect(service: ServiceName, method: string, request: unknown, limit = 100_000, timeoutMs = 60_000): Promise<unknown[]> {
    const stream = this.stream(service, method, request);
    if (!stream) { return Promise.reject(new Error(this.json ? `No method ${method}.` : 'No emulator is connected.')); }
    return new Promise((resolve, reject) => {
      const items: unknown[] = [];
      let done = false;
      const finish = (error?: unknown) => {
        if (done) { return; }
        done = true;
        clearTimeout(timer);
        if (error) { reject(error); } else { resolve(items); }
      };
      const timer = setTimeout(() => { stream.cancel(); finish(new Error(`${service}.${method} took too long.`)); }, timeoutMs);
      stream.on('data', item => {
        items.push(decimalMapKeys(item));
        if (items.length >= limit) { stream.cancel(); finish(); }
      });
      stream.on('end', () => finish());
      // Cancelling ourselves ends with CANCELLED: the items are what was asked for.
      stream.on('error', (error: { code?: number }) => finish(error.code === grpc.status.CANCELLED && items.length >= limit ? undefined : error));
    });
  }

  /** A server stream on the connected target; `binary` keeps bytes as buffers. */
  stream(service: ServiceName, method: string, request: unknown, binary = false): grpc.ClientReadableStream<unknown> | null {
    const set = binary ? this.binary : this.json;
    const fn = set?.[service]?.[method] as ((request: unknown) => grpc.ClientReadableStream<unknown>) | undefined;
    return fn ? fn.call(set![service], request) : null;
  }
}

function closeAll(set: Clients): void {
  for (const client of Object.values(set)) { client.close(); }
}

function call(client: Client, method: string, request: unknown, timeoutMs: number): Promise<unknown> {
  const fn = client[method] as ((request: unknown, options: grpc.CallOptions, callback: (error: unknown, reply: unknown) => void) => void) | undefined;
  if (typeof fn !== 'function') { return Promise.reject(new Error(`No method ${method}.`)); }
  return new Promise((resolve, reject) => {
    fn.call(client, request, { deadline: Date.now() + timeoutMs }, (error, reply) => (error ? reject(error) : resolve(decimalMapKeys(reply))));
  });
}

/**
 * protobufjs keys maps with 64-bit keys (map<uint64, string>, as Bitfield.values) by an 8-character binary hash of
 * the number's little-endian bytes; this rewrites those keys as decimal, as JSON has them. Other keys never hold
 * control characters, so they are left alone.
 */
export function decimalMapKeys(value: unknown): unknown {
  if (Array.isArray(value)) { return value.map(decimalMapKeys); }
  if (value === null || typeof value !== 'object' || Buffer.isBuffer(value)) { return value; }
  const out: Record<string, unknown> = {};
  for (const [key, v] of Object.entries(value)) {
    out[isLongHash(key) ? longHashToDecimal(key) : key] = decimalMapKeys(v);
  }
  return out;
}

const isLongHash = (key: string) =>
  key.length === 8 && /[ -]/.test(key) && [...key].every(c => c.charCodeAt(0) < 0x100);

function longHashToDecimal(key: string): string {
  let n = 0n;
  for (let i = 7; i >= 0; i--) { n = (n << 8n) | BigInt(key.charCodeAt(i)); }
  return n.toString();
}

/** The port in an emulator's port file, once it is complete. */
export function readPort(path: string): number | null {
  if (!existsSync(path)) { return null; }
  try {
    const port = Number((JSON.parse(readFileSync(path, 'utf8')) as { port?: unknown }).port);
    return Number.isInteger(port) && port > 0 && port < 65536 ? port : null;
  } catch {
    // Still being written.
    return null;
  }
}

export const target = new Target();
