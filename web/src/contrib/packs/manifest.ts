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
    /** Where box covers are, by serial: an https URL with {serial} in it (as normalizeSerial writes it), or
     *  {serial:N} for its first N characters. */
    covers?: string;
    /** A JSON file in the pack listing the serials `covers` has, {game: N, serials: […]}, for a source that keeps
     *  covers by release: a game's other release stands in for one it has no cover of. */
    coverIndex?: string;
    /** The console's name in PX86's game database ("PS2"): its artwork, by serial, shows first (through /api/art/gamedb). */
    gameDb?: string;
    /** The pack's game compatibility list (a JSON file in the pack, kept by the Game Compatibility page); compatibility.json when not named. */
    compatibility?: string;
  };
  emulators?: EmulatorSpec[];
  /**
   * When the pack's script loads: "onConsole:<id>" (an emulator for it connects), "onWorkspace:<id>" (one of its
   * workspaces opens), "onOpenFile:<*.ext>" (a file like that opens), "onStartup". Without a script nothing loads.
   */
  activationEvents?: string[];
  /** The script, an ES module exporting activate(api) (and optionally deactivate()). */
  main?: string;
  contributes?: {
    /** Settings, under the pack's name in Settings. */
    /**
     * The pack's settings, under its name in Settings › Emulators; `sections` are sections under that one (the PS2's
     * Online), each `pack.<id>.<section id>`.
     */
    configuration?: {
      title?: string;
      properties: Record<string, SettingSchema>;
      sections?: Array<{ id: string; title?: string; order?: number; properties: Record<string, SettingSchema> }>;
    };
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

/** Where a pack keeps its game compatibility list when console.json names no other file. */
export const DEFAULT_COMPATIBILITY = 'compatibility.json';

/** The console a pack describes, as the console registry keeps it; fileUrl says where the pack's files load from. */
export function consoleFromManifest(m: PackManifest, fileUrl: (file: string) => string = f => f, filePath: (file: string) => string = f => f): ConsoleInfo {
  return {
    gameList: m.console.gameList ? fileUrl(m.console.gameList) : undefined,
    covers: m.console.covers,
    coverIndex: m.console.coverIndex ? fileUrl(m.console.coverIndex) : undefined,
    gameDb: m.console.gameDb,
    compatibility: { url: fileUrl(m.console.compatibility ?? DEFAULT_COMPATIBILITY), path: filePath(m.console.compatibility ?? DEFAULT_COMPATIBILITY) },
    id: m.console.id,
    name: m.console.name,
    games: m.console.games ?? [],
    firmware: m.console.firmware ?? [],
    emulators: (m.emulators ?? []).map(e => ({ ...e, args: [...e.args] })),
    controllers: (m.contributes?.controllers ?? []).map(c => ({ ...c, image: fileUrl(c.image) })),
    packId: m.id,
  };
}

/** The Settings section console packs' sections sit under (Consoles). */
export const PACKS_SETTINGS_SECTION = 'packs';
/** Where emulators without a setting of their own are, by id (one entry of it per emulator in each console's section). */
export const EMULATOR_PATHS_SETTING = 'console.emulatorPaths';

/** A console's Settings section id: other features put that console's settings under it (`parent`). */
export function packSettingsSection(consoleOrPackId: string): string {
  return `pack.${consoleOrPackId}`;
}

/**
 * The pack's console as a Settings section under Consoles: where each of its emulators is on this machine (an
 * emulator with a setting of its own, as Ps2Emulator's ps2Emulator.path, shows that setting in its own section),
 * then the settings the pack contributes. Features with settings for one console (PS2 Online) put their sections
 * under it.
 */
export function configurationFromManifest(m: PackManifest, order: number): ConfigurationNode {
  const properties: Record<string, SettingSchema> = {};
  (m.emulators ?? []).filter(e => !e.pathSetting).forEach((e, i) => {
    properties[`${EMULATOR_PATHS_SETTING}.${e.id}`] = {
      type: 'string', default: '', path: 'file', order: i / 10, title: `${e.name} Path`,
      storedIn: { setting: EMULATOR_PATHS_SETTING, key: e.id },
      description: `Where ${e.name} is on this machine (${(e.programs ?? []).join(', ') || 'its program'}).${e.description ? ` ${e.description}` : ''} Use Existing… in the Consoles view sets it too.`,
    };
  });
  Object.assign(properties, m.contributes?.configuration?.properties ?? {});
  return {
    id: packSettingsSection(m.id), title: m.contributes?.configuration?.title ?? m.name, order, parent: PACKS_SETTINGS_SECTION, properties,
    ...(m.description ? { description: m.description } : {}),
  };
}

/** The sections a pack puts under its own in Settings (its configuration's `sections`). */
export function configurationSectionsFromManifest(m: PackManifest): ConfigurationNode[] {
  return (m.contributes?.configuration?.sections ?? []).map((s, i) => ({
    id: `${packSettingsSection(m.id)}.${s.id}`, title: s.title ?? s.id, order: s.order ?? i,
    parent: packSettingsSection(m.id), properties: s.properties,
  }));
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
