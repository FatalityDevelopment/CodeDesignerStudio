// The consoles Studio knows, and the emulators that run them: contributed by console packs (contrib/packs), read
// by everything console-shaped (New Console Workspace, the workspace editor, launching). Nothing here names a
// console: a console exists because a pack says so.

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';
import { getSetting, updateSetting } from './configuration';

export interface FirmwareSpec {
  /** The name workspaces keep it under, and ${firmware:<name>} fills ("bios", "nvram"). */
  name: string;
  /** The file dialog's title. */
  title: string;
  optional?: boolean;
  /** A setting holding the usual file, offered to new workspaces. */
  setting?: string;
}

export interface EmulatorSpec {
  id: string;
  name: string;
  description?: string;
  /** The setting holding its path; without one the path lives in console.emulatorPaths. */
  pathSetting?: string;
  /** Its program's file names (to recognise it when the user points at one). */
  programs?: string[];
  /** Arguments a new workspace starts it with. Placeholders as in ConsoleWorkspace.emulator. */
  args: string[];
  /** Its MCP server: the emulator's debugger tools, which the chat gets while its path is set. */
  mcp?: EmulatorMcp;
}

/** How an emulator serves its debugger to the chat over MCP: its program run with `args`. */
export interface EmulatorMcp {
  /** Arguments; ${debugServer} is the address of its debug server. */
  args: string[];
  /** The address when Studio is not connected to this emulator (${config:<setting>} allowed). */
  debugServer: string;
  /** The name its Hello gives, which tells that Studio is connected to it (and so where it listens). */
  hello: string;
  /** What the tools do, for the MCP Servers page. */
  description?: string;
}

/** An emulator's MCP server, ready to start. */
export interface EmulatorMcpServer {
  /** The emulator's id, which names the server (its tools are mcp__<id>__<tool>). */
  name: string;
  command: string;
  args: string[];
  description?: string;
}

/** A controller's picture, with where each control is on it (in percent of the picture). */
export interface ControllerArt {
  /** The input device it shows (as Describe names it), or "*" for the console's controller whatever its id. */
  device: string;
  /** Where the picture loads from. */
  image: string;
  width: number;
  height: number;
  /** Control id: [x %, y %]. */
  buttons: Record<string, [number, number]>;
  /** Where each button is on the picture, in its pixels (width × height), for clicking it: a rectangle or a circle.
   *  Buttons without one are a small spot at their point. */
  shapes?: Record<string, { x: number; y: number; w: number; h: number } | { cx: number; cy: number; r: number }>;
  /** Analog sticks: their two axes, the button pressing them, the centre and the radius it is grabbed within
   *  (percent of the width), how far the cap moves at full tilt and the cap's radius (percent of the width). */
  sticks?: Array<{ x: string; y: string; press?: string; at: [number, number]; radius: number; travel?: number; cap?: number }>;
}

export interface ConsoleInfo {
  id: string;
  name: string;
  /** Game file extensions, without dots. */
  games: string[];
  firmware: FirmwareSpec[];
  /** In order of preference. */
  emulators: EmulatorSpec[];
  /** Pictures of its controllers. */
  controllers: ControllerArt[];
  /** The pack it came from. */
  packId: string;
  /** Where its game list loads from (serials, titles, regions). */
  gameList?: string;
  /** Box covers by serial: an https URL template with {serial} (and {serial:N}, its first N characters). */
  covers?: string;
  /** Where the covers' index loads from: the serials `covers` has (see gameInfo's CoverIndex). */
  coverIndex?: string;
  /** The console's name in PX86's game database ("PS2"), whose artwork shows ahead of `covers`. */
  gameDb?: string;
  /** Its game compatibility list: where it loads from and the file it is saved to. */
  compatibility?: { url: string; path: string };
}

export interface ContributedLaunch {
  name: string;
  program: string;
  args: string[];
  cwd?: string;
  /** The console of the pack that brings it (set when the pack registers it). */
  console?: string;
}

const consoleList = signal<ConsoleInfo[]>([]);
const launches = signal<ContributedLaunch[]>([]);

export function registerConsole(info: ConsoleInfo): Disposable {
  consoleList.update(list => [...list, info]);
  return toDisposable(() => consoleList.update(list => list.filter(c => c !== info)));
}

/** The consoles of the enabled packs, by name. Reactive. */
export function consoles(): ConsoleInfo[] {
  return [...consoleList()].sort((a, b) => a.name.localeCompare(b.name));
}

export function consoleInfo(id: string): ConsoleInfo | undefined {
  return consoleList().find(c => c.id === id);
}

/** The picture of a console's input device: the one drawn for it, else the console's default ("*"). */
export function controllerArt(consoleId: string, deviceId: string): ControllerArt | undefined {
  const art = consoleInfo(consoleId)?.controllers ?? [];
  return art.find(a => a.device === deviceId) ?? art.find(a => a.device === '*');
}

export function registerLaunchConfigurations(list: ContributedLaunch[]): Disposable {
  launches.update(all => [...all, ...list]);
  return toDisposable(() => launches.update(all => all.filter(l => !list.includes(l))));
}

/** The launch configurations the enabled packs bring. */
export function contributedLaunchConfigurations(): ContributedLaunch[] {
  return launches();
}

/** An emulator by id, from any console (PX86 runs many). */
export function emulatorSpec(id: string): EmulatorSpec | undefined {
  for (const c of consoleList()) {
    const e = c.emulators.find(x => x.id === id);
    if (e) { return e; }
  }
  return undefined;
}

/** Where an emulator is on this machine, or '' when not set. Reactive. */
export function emulatorPath(id: string): string {
  const spec = emulatorSpec(id);
  if (spec?.pathSetting) { return getSetting<string>(spec.pathSetting) ?? ''; }
  return getSetting<Record<string, string>>('console.emulatorPaths')?.[id] ?? '';
}

export async function setEmulatorPath(id: string, path: string | undefined): Promise<void> {
  const spec = emulatorSpec(id);
  if (spec?.pathSetting) { await updateSetting(spec.pathSetting, path || undefined); return; }
  const paths = { ...(getSetting<Record<string, string>>('console.emulatorPaths') ?? {}) };
  if (path) { paths[id] = path; } else { delete paths[id]; }
  await updateSetting('console.emulatorPaths', Object.keys(paths).length ? paths : undefined);
}

/**
 * The MCP servers of the emulators that are set up, for the chat. Each attaches to the emulator Studio is
 * connected to when that is this emulator (`connected`: its address and its Hello's emulator name), else to the
 * address its pack names.
 */
export function emulatorMcpServers(connected: { address?: string; emulator?: string } | null): EmulatorMcpServer[] {
  const servers: EmulatorMcpServer[] = [];
  const seen = new Set<string>();
  for (const info of consoleList()) {
    for (const e of info.emulators) {
      const command = emulatorPath(e.id);
      if (!e.mcp || !command || seen.has(e.id)) { continue; }
      seen.add(e.id);
      const address = connected?.address && connected.emulator === e.mcp.hello
        ? connected.address
        : e.mcp.debugServer.replace(/\$\{config:([\w.-]+)\}/g, (_, key: string) => String(getSetting(key) ?? ''));
      servers.push({
        name: e.id,
        command,
        args: e.mcp.args.map(a => a.replace(/\$\{debugServer\}/g, address)),
        description: e.mcp.description,
      });
    }
  }
  return servers;
}

/** Fills ${emulator:<id>} with that emulator's path. */
export function fillEmulatorPaths(text: string): string {
  return text.replace(/\$\{emulator:([\w-]+)\}/g, (_, id: string) => emulatorPath(id));
}
