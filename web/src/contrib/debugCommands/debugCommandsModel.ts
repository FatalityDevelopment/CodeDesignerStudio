// Code Designer's Debug page list: `Mods/debug-commands.json`, a user-edited list of script commands (bots, lobby
// tools, memory pokes...) shown as cards and run in a terminal. Read and written in Code Designer's format, so the
// same file serves both tools.

/** One entry of `debug-commands.json`. */
export interface DebugCommand {
  id: string;
  /** Section heading, e.g. "SOCOM II · Bots". */
  group: string;
  name: string;
  description?: string;
  /** Program that runs the script, e.g. "python". Empty for plain shell commands. */
  interpreter?: string;
  /** Script path, relative to the working folder (normally the Mods folder). Empty for plain commands. */
  script?: string;
  /** Script arguments, or the whole command line when there is no script. */
  args?: string;
  /** Working folder relative to the Mods folder ("" = Mods, ".." = its parent). */
  cwd?: string;
  /** Help: a Markdown file relative to the Mods folder, optionally `#heading`. */
  readme?: string;
}

export interface DebugCommandsFile {
  version: number;
  commands: DebugCommand[];
}

/** The file inside the Mods folder. */
export const COMMANDS_FILE = 'debug-commands.json';

const text = (v: unknown) => (typeof v === 'string' ? v : '');

/** The list from the file's text; entries without a name are skipped, ids are made up where missing. */
export function parseCommands(json: string): DebugCommandsFile {
  const data = JSON.parse(json.replace(/^﻿/, '')) as { version?: unknown; commands?: unknown };
  const taken = new Set<string>();
  const commands: DebugCommand[] = [];
  for (const raw of Array.isArray(data.commands) ? data.commands as Array<Record<string, unknown>> : []) {
    if (!raw || typeof raw !== 'object' || !text(raw.name).trim()) { continue; }
    const command: DebugCommand = { id: '', group: text(raw.group) || 'General', name: text(raw.name) };
    for (const key of ['description', 'interpreter', 'script', 'args', 'cwd', 'readme'] as const) {
      if (text(raw[key])) { command[key] = text(raw[key]); }
    }
    command.id = uniqueId(text(raw.id) || command.name, taken);
    commands.push(command);
  }
  return { version: typeof data.version === 'number' ? data.version : 1, commands };
}

/** The file as Code Designer writes it: two-space JSON, empty fields left out. */
export function serializeCommands(file: DebugCommandsFile): string {
  const commands = file.commands.map(c => {
    const out: Record<string, string> = { id: c.id, group: c.group, name: c.name };
    for (const key of ['description', 'interpreter', 'script', 'args', 'cwd', 'readme'] as const) {
      if (c[key]?.trim()) { out[key] = c[key]!; }
    }
    return out;
  });
  return `${JSON.stringify({ version: file.version || 1, commands }, null, 2)}\n`;
}

/** An id made from `base` ("Add bots" → "add-bots"), with a number added if `taken` has it. */
export function uniqueId(base: string, taken: Set<string>): string {
  const slug = base.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'command';
  let id = slug;
  for (let k = 2; taken.has(id); k++) { id = `${slug}-${k}`; }
  taken.add(id);
  return id;
}

/** The command line typed into the terminal: `interpreter script args` (the script quoted if it has spaces), or
 *  just the args when there is no script. */
export function commandLine(c: Pick<DebugCommand, 'interpreter' | 'script' | 'args'>): string {
  const script = (c.script ?? '').trim();
  const args = (c.args ?? '').trim();
  if (!script) { return args; }
  const quoted = /\s/.test(script) ? `"${script}"` : script;
  return [c.interpreter?.trim(), quoted, args].filter(Boolean).join(' ');
}

/** Commands by group, groups in the order they first appear. */
export function groupCommands(commands: ReadonlyArray<DebugCommand>): Array<{ name: string; commands: DebugCommand[] }> {
  const groups = new Map<string, DebugCommand[]>();
  for (const c of commands) { groups.set(c.group, [...groups.get(c.group) ?? [], c]); }
  return [...groups].map(([name, list]) => ({ name, commands: list }));
}

/** Whether a command matches a search: every word in its name, group, description, command line or help. */
export function matches(c: DebugCommand, search: string): boolean {
  const hay = `${c.name} ${c.group} ${c.description ?? ''} ${commandLine(c)} ${c.readme ?? ''}`.toLowerCase();
  return search.toLowerCase().split(/\s+/).filter(Boolean).every(word => hay.includes(word));
}
