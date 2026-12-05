// A console pack's console.json, as the workbench reads it (the server checks the required parts, server/src/packs).

import type { ConfigurationNode, SettingSchema } from '../../platform/configuration';
import type { ConsoleInfo, ContributedLaunch, ControllerArt, EmulatorSpec, FirmwareSpec } from '../../platform/consoles';

export interface PackManifest {
  id: string;
  name: string;
  version: string;
  publisher?: string;
  description?: string;
  console: {
    id: string; name: string; games?: string[]; firmware?: FirmwareSpec[];
    /** A JSON file in the pack listing the console's games: {fields: ["serial", "title", "region"], games: [[…], …]}. */
    gameList?: string;
    /** Where box covers are, by serial: an https URL with {serial} in it (as normalizeSerial writes it). */
    covers?: string;
    /** The console's name in PX86's game database ("PS2"): its artwork, by serial, shows first (through /api/art/gamedb). */
    gameDb?: string;
    /** The pack's game compatibility list (a JSON file in the pack, kept by the Game Compatibility page). */
    compatibility?: string;
  };
  emulators?: EmulatorSpec[];
  /**
   * When the pack's script loads: "onConsole:<id>" (an emulator for it connects), "onWorkspace:<id>" (one of its
   * workspaces opens), "onOpenFile:<*.ext>" (a file like that opens), "onMediaBrowse" (the AI's media tools look for
   * readers of save media), "onStartup". Without a script nothing loads.
   */
  activationEvents?: string[];
  /** The script, an ES module exporting activate(api) (and optionally deactivate()). */
  main?: string;
  contributes?: {
    /** Settings, under the pack's name in Settings. */
    configuration?: { title?: string; properties: Record<string, SettingSchema> };
    launchConfigurations?: ContributedLaunch[];
    /**
     * Files the pack's script opens in its own editor ({pattern: "*.ps2", editor: "ps2.memoryCard"}). Declared here so
     * opening one starts the script, which registers the editor type. With `folders`, a folder of that name opens in
     * the editor too (PCSX2's folder memory cards, named like Mcd001.ps2).
     */
    fileEditors?: Array<{ pattern: string; editor: string; icon?: string; folders?: boolean }>;
    /** Controller pictures for Console Setup; `image` is a file in the pack. */
    controllers?: ControllerArt[];
    /** Cheat formats the script registers; opening Convert Cheat Codes loads it ("onCheatFormats"). */
    cheatFormats?: Array<{ id: string; name: string }>;
    /**
     * Register maps (JSON files in the pack, as `ps2 hardware-map` writes them) whose registers fill in what an
     * emulator's Describe leaves out. Fetched when a target for the pack's console connects.
     */
    hardwareMaps?: Array<{ file: string }>;
  };
}

export interface InstalledPack {
  id: string;
  location: 'builtin' | 'user';
  dir: string;
  manifest: PackManifest;
  problems: string[];
  /** A user pack in place of the shipped one. */
  overrides?: boolean;
}

/** The console a pack describes, as the console registry keeps it; fileUrl says where the pack's files load from. */
export function consoleFromManifest(m: PackManifest, fileUrl: (file: string) => string = f => f, filePath: (file: string) => string = f => f): ConsoleInfo {
  return {
    gameList: m.console.gameList ? fileUrl(m.console.gameList) : undefined,
    covers: m.console.covers,
    gameDb: m.console.gameDb,
    compatibility: m.console.compatibility ? { url: fileUrl(m.console.compatibility), path: filePath(m.console.compatibility) } : undefined,
    id: m.console.id,
    name: m.console.name,
    games: m.console.games ?? [],
    firmware: m.console.firmware ?? [],
    emulators: (m.emulators ?? []).map(e => ({ ...e, args: [...e.args] })),
    controllers: (m.contributes?.controllers ?? []).map(c => ({ ...c, image: fileUrl(c.image) })),
    packId: m.id,
  };
}

/** The pack's settings as a Settings section, or undefined when it has none. */
export function configurationFromManifest(m: PackManifest, order: number): ConfigurationNode | undefined {
  const c = m.contributes?.configuration;
  if (!c || !Object.keys(c.properties ?? {}).length) { return undefined; }
  return { id: `pack.${m.id}`, title: c.title ?? m.name, order, properties: c.properties };
}

/** Whether an event ("onConsole:ps2", "onOpenFile:C:\\games\\mario.z64") wakes a pack with these events. */
export function matchesActivation(events: string[] | undefined, event: string): boolean {
  const [kind, value = ''] = splitEvent(event);
  return (events ?? []).some(e => {
    const [k, pattern = ''] = splitEvent(e);
    if (k !== kind) { return false; }
    if (kind === 'onOpenFile') { return globMatches(pattern, value); }
    return pattern.toLowerCase() === value.toLowerCase();
  });
}

function splitEvent(event: string): [string, string?] {
  const i = event.indexOf(':');
  return i < 0 ? [event] : [event.slice(0, i), event.slice(i + 1)];
}

/** A file-name glob (* and ?), matched against the path's last part, ignoring case. */
export function globMatches(glob: string, path: string): boolean {
  const name = path.split(/[\\/]/).pop() ?? path;
  const re = new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.')}$`, 'i');
  return re.test(name);
}

/** The activation events a pack's script can never miss: its console's, plus its own. */
export function activationEvents(m: PackManifest): string[] {
  return [...new Set([
    `onConsole:${m.console.id}`, `onWorkspace:${m.console.id}`, ...(m.contributes?.cheatFormats?.length ? ['onCheatFormats'] : []),
    ...(m.activationEvents ?? []),
  ])];
}
