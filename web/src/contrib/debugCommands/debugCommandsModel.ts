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

// ── Categories ──────────────────────────────────────────────────────────────────────────────────────────────

/** What separates a group's levels: "SOCOM II · Bots" is Bots under SOCOM II. */
export const GROUP_SEPARATOR = ' · ';

/** A category of the table of contents: a group, or the first part of several groups' names. */
export interface Category {
  /** The full path, e.g. "SOCOM II" or "SOCOM II · Bots". */
  path: string;
  /** Its last part, e.g. "Bots". */
  name: string;
  /** Commands in it and under it. */
  count: number;
  children: Category[];
}

/** Whether a command is in `category` or under it ('' is every command). */
export function inCategory(c: DebugCommand, category: string): boolean {
  return !category || c.group === category || c.group.startsWith(category + GROUP_SEPARATOR);
}

/** The groups as a tree, in the order they first appear. */
export function categoryTree(commands: ReadonlyArray<DebugCommand>): Category[] {
  const root: Category = { path: '', name: '', count: 0, children: [] };
  for (const c of commands) {
    let node = root;
    node.count++;
    const parts = c.group.split(GROUP_SEPARATOR).map(p => p.trim()).filter(Boolean);
    parts.forEach((name, i) => {
      const path = parts.slice(0, i + 1).join(GROUP_SEPARATOR);
      let child = node.children.find(x => x.path === path);
      if (!child) { child = { path, name, count: 0, children: [] }; node.children.push(child); }
      child.count++;
      node = child;
    });
  }
  return root.children;
}

// ── Command-line highlighting ────────────────────────────────────────────────────────────────────────────────

export type TokenKind =
  | 'program' | 'path' | 'subcommand' | 'flag' | 'param' | 'string' | 'number' | 'variable' | 'operator' | 'text' | 'space';

export interface Token { kind: TokenKind; text: string }

const OPERATORS = ['&&', '||', ';', '|', '>', '<', '&'];
const PATH = /[\\/]|\.(py|ps1|sh|bat|cmd|exe|js|ts|json|bin|elf|iso)$/i;
const NUMBER = /^-?(0x[0-9a-f]+|\d+(\.\d+)?)$/i;

/**
 * A command line in coloured pieces, for the cards: each statement's program, script paths, the script's
 * subcommand, flags, `name=value` parameters, quoted strings, numbers, `$variables` and the operators between
 * statements. Joined back together, the pieces are the line.
 */
export function highlightCommand(line: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  let expect: 'program' | 'subcommand' | 'args' = 'program';
  const push = (kind: TokenKind, text: string) => { if (text) { tokens.push({ kind, text }); } };
  while (i < line.length) {
    const ch = line[i];
    if (/\s/.test(ch)) {
      let j = i; while (j < line.length && /\s/.test(line[j])) { j++; }
      push('space', line.slice(i, j)); i = j; continue;
    }
    const op = OPERATORS.find(o => line.startsWith(o, i));
    if (op) { push('operator', op); i += op.length; expect = 'program'; continue; }
    if (ch === '"' || ch === '\'') {
      let j = i + 1; while (j < line.length && line[j] !== ch) { j++; }
      const text = line.slice(i, Math.min(j + 1, line.length));
      const inner = text.slice(1, -1);
      if (expect === 'program') { push(PATH.test(inner) ? 'path' : 'program', text); expect = 'subcommand'; }
      else if (PATH.test(inner) && expect !== 'args') { push('path', text); expect = 'subcommand'; }
      else { push('string', text); }
      i = j + 1; continue;
    }
    let j = i;
    while (j < line.length && !/\s/.test(line[j]) && !OPERATORS.some(o => line.startsWith(o, j)) && line[j] !== '"' && line[j] !== '\'') { j++; }
    const word = line.slice(i, j);
    i = j;
    if (word.startsWith('$')) { push('variable', word); expect = 'args'; continue; }
    if (expect === 'program') {
      push(PATH.test(word) ? 'path' : 'program', word);
      expect = 'subcommand';
      continue;
    }
    if (word === '=') { push('operator', word); continue; }
    if (/^--?[A-Za-z]/.test(word)) {
      const eq = word.indexOf('=');
      if (eq > 0) { push('flag', word.slice(0, eq)); push('operator', '='); pushValue(word.slice(eq + 1)); }
      else { push('flag', word); }
      continue;
    }
    if (PATH.test(word) && expect !== 'args') { push('path', word); expect = 'subcommand'; continue; }
    const eq = word.indexOf('=');
    if (eq > 0 && /^[A-Za-z_][\w.-]*$/.test(word.slice(0, eq))) {
      push('param', word.slice(0, eq)); push('operator', '='); pushValue(word.slice(eq + 1)); continue;
    }
    if (NUMBER.test(word)) { push('number', word); continue; }
    if (expect === 'subcommand') { push('subcommand', word); expect = 'args'; continue; }
    push(PATH.test(word) ? 'path' : 'text', word);
  }
  return tokens;

  function pushValue(value: string) {
    if (value) { tokens.push({ kind: NUMBER.test(value) ? 'number' : 'string', text: value }); }
  }
}

// ── Import ───────────────────────────────────────────────────────────────────────────────────────────────────

const SAME_FIELDS = ['group', 'name', 'description', 'interpreter', 'script', 'args', 'cwd', 'readme'] as const;

function same(a: DebugCommand, b: DebugCommand): boolean {
  return SAME_FIELDS.every(k => (a[k] ?? '').trim() === (b[k] ?? '').trim());
}

/**
 * `incoming` added to `existing`: a command already there (every field the same) is skipped; one whose id is
 * taken by a different command gets a new id. Returns the list and how many were added and skipped.
 */
export function mergeCommands(existing: ReadonlyArray<DebugCommand>, incoming: ReadonlyArray<DebugCommand>): { commands: DebugCommand[]; added: number; skipped: number } {
  const commands = [...existing];
  const taken = new Set(existing.map(c => c.id));
  let added = 0;
  let skipped = 0;
  for (const c of incoming) {
    if (commands.some(x => same(x, c))) { skipped++; continue; }
    const id = taken.has(c.id) ? uniqueId(c.id || c.name, taken) : (taken.add(c.id), c.id);
    commands.push({ ...c, id });
    added++;
  }
  return { commands, added, skipped };
}
