// Agents, skills and instruction files, as Claude Code reads them, so what is made here is what the chat uses:
//   agents        ~/.claude/agents/<name>.md            <folder>/.claude/agents/<name>.md
//   skills        ~/.claude/skills/<name>/SKILL.md      <folder>/.claude/skills/<name>/SKILL.md
//   commands      ~/.claude/commands/<name>.md          <folder>/.claude/commands/<name>.md   (/name in the chat)
//   instructions  ~/.claude/CLAUDE.md                   <folder>/CLAUDE.md, <folder>/.claude/CLAUDE.md
// Agents and skills are Markdown with YAML front matter (name, description, ...).

import { existsSync } from 'node:fs';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { join } from 'node:path';

export type Scope = 'user' | 'project';

export interface Customization {
  kind: 'agent' | 'skill' | 'command' | 'instructions';
  scope: Scope;
  name: string;
  description: string;
  path: string;
  /** Agents: the model it asks for, if any. */
  model?: string;
}

/** The simple front matter Claude Code's files use: `key: value` lines, quoted or folded (`>`/`|`) values. */
export function frontMatter(text: string): Record<string, string> {
  const match = /^---\r?\n([\s\S]*?)\r?\n---/.exec(text);
  if (!match) { return {}; }
  const out: Record<string, string> = {};
  const lines = match[1].split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const kv = /^([A-Za-z][\w-]*):\s*(.*)$/.exec(lines[i]);
    if (!kv) { continue; }
    let value = kv[2].trim();
    if (value === '>' || value === '|' || value === '>-' || value === '|-') {
      const block: string[] = [];
      while (i + 1 < lines.length && /^\s+\S/.test(lines[i + 1])) { block.push(lines[++i].trim()); }
      value = block.join(value.startsWith('>') ? ' ' : '\n');
    } else if (/^(["']).*\1$/.test(value)) {
      value = value.slice(1, -1);
    }
    out[kv[1]] = value;
  }
  return out;
}

function roots(scope: Scope, cwd: string | null): string | null {
  return scope === 'user' ? join(homedir(), '.claude') : cwd ? join(cwd, '.claude') : null;
}

async function agentsIn(dir: string, scope: Scope): Promise<Customization[]> {
  let names: string[] = [];
  try { names = (await readdir(dir)).filter(n => n.endsWith('.md')); } catch { return []; }
  return Promise.all(names.map(async n => {
    const path = join(dir, n);
    const fm = frontMatter(await readFile(path, 'utf8').catch(() => ''));
    return { kind: 'agent' as const, scope, name: fm.name || n.replace(/\.md$/, ''), description: fm.description ?? '', path, ...(fm.model ? { model: fm.model } : {}) };
  }));
}

async function skillsIn(dir: string, scope: Scope): Promise<Customization[]> {
  let entries: string[] = [];
  try { entries = (await readdir(dir, { withFileTypes: true })).filter(d => d.isDirectory() && !d.name.startsWith('.')).map(d => d.name); } catch { return []; }
  const found = await Promise.all(entries.map(async n => {
    const path = join(dir, n, 'SKILL.md');
    if (!existsSync(path)) { return null; }
    const fm = frontMatter(await readFile(path, 'utf8').catch(() => ''));
    return { kind: 'skill' as const, scope, name: fm.name || n, description: fm.description ?? '', path };
  }));
  return found.filter((c): c is NonNullable<typeof c> => c !== null);
}

/** Custom slash commands: <name>.md in commands/, and one folder deep (commands/<group>/<name>.md). */
async function commandsIn(dir: string, scope: Scope): Promise<Customization[]> {
  const out: Customization[] = [];
  const scan = async (folder: string, depth: number) => {
    let entries;
    try { entries = await readdir(folder, { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      const path = join(folder, e.name);
      if (e.isDirectory() && depth === 0 && !e.name.startsWith('.')) { await scan(path, 1); }
      else if (e.isFile() && e.name.endsWith('.md')) {
        const fm = frontMatter(await readFile(path, 'utf8').catch(() => ''));
        out.push({ kind: 'command', scope, name: e.name.replace(/\.md$/, ''), description: fm.description ?? '', path });
      }
    }
  };
  await scan(dir, 0);
  return out;
}

export async function listCustomizations(cwd: string | null): Promise<Customization[]> {
  const out: Customization[] = [];
  for (const scope of ['user', 'project'] as Scope[]) {
    const root = roots(scope, cwd);
    if (!root) { continue; }
    out.push(...await agentsIn(join(root, 'agents'), scope), ...await skillsIn(join(root, 'skills'), scope), ...await commandsIn(join(root, 'commands'), scope));
  }
  const instructions: Array<[Scope, string, string]> = [['user', join(homedir(), '.claude', 'CLAUDE.md'), 'Your instructions (every folder)']];
  if (cwd) {
    instructions.push(['project', join(cwd, 'CLAUDE.md'), 'Project instructions (shared with the repository)']);
    instructions.push(['project', join(cwd, '.claude', 'CLAUDE.md'), 'Project instructions (.claude folder)']);
  }
  for (const [scope, path, description] of instructions) {
    if (existsSync(path)) { out.push({ kind: 'instructions', scope, name: 'CLAUDE.md', description, path }); }
  }
  return out;
}

export const NAME = /^[a-z0-9][a-z0-9-]{0,63}$/;

function yamlString(text: string): string {
  return /^[\w\s.,()'/-]*$/.test(text) && !/^\s|\s$/.test(text) ? text : JSON.stringify(text);
}

export function agentTemplate(name: string, description: string): string {
  return `---\nname: ${name}\ndescription: ${yamlString(description)}\ntools: Read, Grep, Glob\nmodel: inherit\n---\n\n`
    + 'You are a specialist for this task. Describe here what the agent does, how it works and what it returns.\n';
}

export function commandTemplate(description: string): string {
  return `---\ndescription: ${yamlString(description)}\nargument-hint: [what to work on]\n---\n\n`
    + 'Write the prompt this command sends. $ARGUMENTS is replaced by what follows the command.\n';
}

export function skillTemplate(name: string, description: string): string {
  const title = name.split('-').map(w => w[0]?.toUpperCase() + w.slice(1)).join(' ');
  return `---\nname: ${name}\ndescription: ${yamlString(description)}\n---\n\n# ${title}\n\n`
    + 'Write the steps, conventions and checks Claude should follow when this skill applies.\n';
}

/** Creates an agent, skill or instructions file from a template; refuses to overwrite one. Returns its path. */
export async function createCustomization(kind: Customization['kind'], scope: Scope, cwd: string | null, name: string, description: string): Promise<string> {
  const root = roots(scope, cwd);
  if (!root) { throw new Error('Open a folder for a project agent, skill or instructions file.'); }
  let path: string;
  let content: string;
  if (kind === 'instructions') {
    path = scope === 'user' ? join(root, 'CLAUDE.md') : join(cwd!, 'CLAUDE.md');
    content = '# Instructions\n\nWhat Claude should know and do in every conversation here.\n';
  } else {
    if (!NAME.test(name)) { throw new Error('A name is lower-case letters, digits and dashes.'); }
    if (!description.trim()) { throw new Error('A description is needed: it is how Claude decides when to use it.'); }
    if (kind === 'agent') {
      path = join(root, 'agents', `${name}.md`);
      content = agentTemplate(name, description.trim());
    } else if (kind === 'command') {
      path = join(root, 'commands', `${name}.md`);
      content = commandTemplate(description.trim());
    } else {
      path = join(root, 'skills', name, 'SKILL.md');
      content = skillTemplate(name, description.trim());
    }
  }
  if (existsSync(path)) { throw new Error(`${path} already exists.`); }
  await mkdir(join(path, '..'), { recursive: true });
  await writeFile(path, content, { flag: 'wx' });
  return path;
}
