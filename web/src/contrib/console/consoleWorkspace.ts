// Console workspaces: one file per game project, typed by console (.cdps2, .cdn64, .cdsnes …), holding how to
// run it (the emulator and its arguments, the game, BIOS / firmware), its media (memory cards and other storage
// by slot), its controller bindings and the editors to open. Paths are kept relative to the file when they are
// inside its folder, so a project folder can move or be shared.

import { signal } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { basename, dirname, fs, isInside, joinPath, relativePath } from '../../platform/fileSystem';
import type { LaunchConfig } from './consoleService';
import type { PortBindings } from './inputMap';

export const WORKSPACE_VERSION = 1;

export interface ConsoleWorkspace {
  version: number;
  /** The console's id, as emulators describe it ("ps2", "n64", "snes"…). */
  console: string;
  name: string;
  /** How to start the emulator. Placeholders: ${game}, ${firmware:<name>} (and ${bios}, ${nvram} for
   * ${firmware:bios} / ${firmware:nvram}), ${workspaceDir}, ${portFile}, and the launch configuration's
   * ${config:<setting>} and ${pickFile:<title>}. */
  emulator: { program: string; args: string[]; cwd?: string };
  game?: string;
  /** Firmware files by name: bios, nvram, arm9-bios… */
  firmware?: Record<string, string>;
  /** Media per storage slot id ("memcard-1": "cards/slot1.ps2"), inserted after the emulator starts. */
  storage?: Record<string, string>;
  /** Controller bindings per port id; they take the place of the settings' while this workspace is open. */
  controllers?: Record<string, PortBindings>;
  /** Editors to open after starting: game, disassembly, memory, setup. */
  layout?: { editors: string[] };
}

export interface ConsoleInfo {
  id: string;
  name: string;
  /** The emulator a new workspace starts with: a program (often a setting) and arguments. */
  emulator: { program: string; args: string[] };
  /** Firmware names a new workspace asks for, with file dialog titles. */
  firmware: Array<{ name: string; title: string; optional?: boolean }>;
  /** Game file extensions, without dots. */
  games: string[];
}

/** Consoles a workspace can be made for. PX86 consoles take the protocol's own flags (docs/px86-implementation-spec.md). */
export const CONSOLES: ConsoleInfo[] = [
  {
    id: 'ps2', name: 'PlayStation 2',
    emulator: {
      program: '${config:ps2Emulator.path}',
      args: ['bios', '${bios}', '--nvram', '${nvram}', '--disc', '${game}', '--debug-server', '0', '--port-file', '${portFile}'],
    },
    firmware: [{ name: 'bios', title: 'Choose the PS2 BIOS (scphNNNNN.bin)' }, { name: 'nvram', title: 'Choose the NVRAM file (scphNNNNN.nvm)', optional: true }],
    games: ['iso', 'bin', 'cso'],
  },
  ...([
    ['n64', 'Nintendo 64', ['z64', 'n64', 'v64']],
    ['snes', 'Super Nintendo', ['sfc', 'smc']],
    ['nes', 'Nintendo Entertainment System', ['nes']],
    ['gba', 'Game Boy Advance', ['gba']],
    ['gbc', 'Game Boy Color', ['gbc']],
    ['gb', 'Game Boy', ['gb']],
    ['nds', 'Nintendo DS', ['nds']],
    ['ps1', 'PlayStation', ['cue', 'bin', 'iso']],
    ['gc', 'GameCube', ['iso', 'gcm', 'rvz']],
  ] as Array<[string, string, string[]]>).map(([id, name, games]): ConsoleInfo => ({
    id, name, games, firmware: [],
    emulator: { program: '', args: ['${game}', '-cdp', '0', '-cdp-port-file', '${portFile}'] },
  })),
];

export function consoleInfo(id: string): ConsoleInfo | undefined {
  return CONSOLES.find(c => c.id === id);
}

/** A console's workspace file extension: .cd<console id>. */
export function workspaceExtension(consoleId: string): string {
  return `.cd${consoleId}`;
}

/** The console a workspace file is for, from its extension; undefined for other files. */
export function workspaceConsole(path: string): string | undefined {
  const m = /\.cd([a-z0-9]+)$/i.exec(path);
  return m ? m[1].toLowerCase() : undefined;
}

/** Checks a parsed workspace; the problems, or none. */
export function validateWorkspace(value: unknown): string[] {
  const problems: string[] = [];
  const w = value as Partial<ConsoleWorkspace> | null;
  if (!w || typeof w !== 'object') { return ['The file is not a JSON object.']; }
  if (typeof w.console !== 'string' || !w.console) { problems.push('"console" names the console (like "ps2").'); }
  if (!w.emulator || typeof w.emulator !== 'object') { problems.push('"emulator" says how to start it: {"program", "args"}.'); }
  else {
    if (typeof w.emulator.program !== 'string') { problems.push('"emulator.program" is the emulator\'s path (or a ${config:…} setting).'); }
    if (!Array.isArray(w.emulator.args) || w.emulator.args.some(a => typeof a !== 'string')) { problems.push('"emulator.args" is a list of strings.'); }
  }
  for (const key of ['firmware', 'storage', 'controllers'] as const) {
    if (w[key] !== undefined && (typeof w[key] !== 'object' || Array.isArray(w[key]))) { problems.push(`"${key}" is an object.`); }
  }
  return problems;
}

export function parseWorkspace(text: string): { workspace?: ConsoleWorkspace; problems: string[] } {
  let value: unknown;
  try { value = JSON.parse(text); } catch (err) { return { problems: [`Not valid JSON: ${(err as Error).message}`] }; }
  const problems = validateWorkspace(value);
  if (problems.length) { return { problems }; }
  const w = value as ConsoleWorkspace;
  return { workspace: { ...w, name: w.name || 'Console workspace', version: w.version ?? WORKSPACE_VERSION }, problems: [] };
}

export function serializeWorkspace(workspace: ConsoleWorkspace): string {
  return `${JSON.stringify(workspace, null, 2)}\n`;
}

/** A path as the workspace keeps it: relative to the workspace's folder when inside it. */
export function toWorkspacePath(workspaceFile: string, path: string): string {
  const dir = dirname(workspaceFile);
  return isInside(path, dir) ? relativePath(path, dir) : path;
}

/** A path from the workspace as an absolute path. */
export function fromWorkspacePath(workspaceFile: string, path: string): string {
  if (!path || /^[a-z]:[\\/]|^[\\/]|^\$\{/i.test(path)) { return path; }
  return joinPath(dirname(workspaceFile), ...path.split(/[\\/]/));
}

/** The launch configuration a workspace starts with: its own placeholders filled, the rest left to launch(). */
export function workspaceLaunch(workspaceFile: string, w: ConsoleWorkspace): LaunchConfig {
  const firmware = Object.fromEntries(Object.entries(w.firmware ?? {}).map(([k, v]) => [k, fromWorkspacePath(workspaceFile, v)]));
  const fill = (text: string) => text
    .replace(/\$\{game\}/g, w.game ? fromWorkspacePath(workspaceFile, w.game) : '')
    .replace(/\$\{firmware:([\w-]+)\}/g, (_, name: string) => firmware[name] ?? '')
    .replace(/\$\{(bios|nvram)\}/g, (_, name: string) => firmware[name] ?? '')
    .replace(/\$\{workspaceDir\}/g, dirname(workspaceFile));
  return {
    name: w.name,
    program: fill(w.emulator.program),
    args: w.emulator.args.map(fill),
    cwd: w.emulator.cwd ? fill(fromWorkspacePath(workspaceFile, w.emulator.cwd)) : dirname(workspaceFile),
  };
}

// ------------------------------------------------------------------ the open workspace

/** The console workspace opened last (its file and contents), which F5 starts. */
export const activeWorkspace = signal<{ path: string; workspace: ConsoleWorkspace } | null>(null);
const remembered = loadJson<{ path: string | null }>('consoleWorkspace', { path: null });

export async function readWorkspace(path: string): Promise<{ workspace?: ConsoleWorkspace; problems: string[] }> {
  try {
    const { bytes } = await fs.read(path);
    return parseWorkspace(new TextDecoder().decode(bytes));
  } catch (err) {
    return { problems: [(err as Error).message] };
  }
}

export async function writeWorkspace(path: string, workspace: ConsoleWorkspace): Promise<void> {
  await fs.write(path, new TextEncoder().encode(serializeWorkspace(workspace)), { create: true });
  if (activeWorkspace()?.path === path) { activeWorkspace.set({ path, workspace }); }
}

export function setActiveWorkspace(path: string, workspace: ConsoleWorkspace): void {
  activeWorkspace.set({ path, workspace });
  saveJson('consoleWorkspace', { path });
}

/** Reopens the workspace that was active when the workbench closed. */
export async function restoreActiveWorkspace(): Promise<void> {
  if (!remembered.path) { return; }
  const { workspace } = await readWorkspace(remembered.path);
  if (workspace) { activeWorkspace.set({ path: remembered.path, workspace }); }
}

/** A new workspace for a console, as New Console Workspace writes it. */
export function newWorkspace(info: ConsoleInfo, name: string, program?: string): ConsoleWorkspace {
  return {
    version: WORKSPACE_VERSION,
    console: info.id,
    name,
    emulator: { program: program ?? info.emulator.program, args: [...info.emulator.args] },
    firmware: {},
    storage: {},
    controllers: {},
    layout: { editors: ['game'] },
  };
}

export function workspaceTitle(path: string): string {
  return basename(path).replace(/\.cd[a-z0-9]+$/i, '');
}
