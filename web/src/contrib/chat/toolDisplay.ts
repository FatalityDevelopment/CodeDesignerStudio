// How a tool call reads in the chat: an icon, a verb and what it acted on ("Ran `npm test`", "Edited files.ts"),
// the way VS Code's chat summarises tool calls.

export interface ToolDisplay {
  icon: string;
  verb: string;
  /** The file, command, pattern or URL, shortened for the card's title. */
  target?: string;
  /** A file the card can open. */
  path?: string;
}

function base(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

function firstLine(text: string, max = 80): string {
  const line = text.split('\n')[0];
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

export function describeTool(name: string, input: unknown): ToolDisplay {
  const i = (input ?? {}) as Record<string, unknown>;
  const str = (k: string) => (typeof i[k] === 'string' ? (i[k] as string) : undefined);
  const path = str('file_path') ?? str('notebook_path') ?? str('path');
  switch (name) {
    case 'Read': return { icon: 'file', verb: 'Read', target: path && base(path), path };
    case 'Write': return { icon: 'new-file', verb: 'Wrote', target: path && base(path), path };
    case 'Edit': case 'MultiEdit': case 'NotebookEdit': return { icon: 'edit', verb: 'Edited', target: path && base(path), path };
    case 'Bash': case 'PowerShell': return { icon: 'terminal', verb: 'Ran', target: str('command') && firstLine(str('command')!) };
    case 'Grep': return { icon: 'search', verb: 'Searched for', target: str('pattern') };
    case 'Glob': return { icon: 'search', verb: 'Found files matching', target: str('pattern') };
    case 'WebFetch': return { icon: 'globe', verb: 'Fetched', target: str('url') };
    case 'WebSearch': return { icon: 'globe', verb: 'Searched the web for', target: str('query') };
    case 'Task': case 'Agent': return { icon: 'hubot', verb: 'Delegated', target: str('description') };
    case 'TodoWrite': return { icon: 'checklist', verb: 'Updated the plan' };
    default: {
      const mcp = /^mcp__([^_]+(?:_[^_]+)*)__(.+)$/.exec(name);
      if (mcp) { return { icon: 'plug', verb: `${mcp[1]}:`, target: mcp[2] }; }
      return { icon: 'tools', verb: name };
    }
  }
}

/** The question an approval asks: "Allow Claude to run `npm test`?" */
export function permissionQuestion(name: string, input: unknown): string {
  const d = describeTool(name, input);
  const verb = { Ran: 'run', Edited: 'edit', Wrote: 'write', Read: 'read', Fetched: 'fetch' }[d.verb] ?? `use ${name} on`;
  return d.target ? `Allow Claude to ${verb} ${d.target}?` : `Allow Claude to use ${name}?`;
}

/** A unified-looking diff of an Edit call's old and new text, line by line. */
export function editDiff(input: unknown): Array<{ kind: '-' | '+'; text: string }> | null {
  const i = (input ?? {}) as { old_string?: unknown; new_string?: unknown; content?: unknown; edits?: unknown };
  const lines = (text: unknown, kind: '-' | '+') => (typeof text === 'string' ? text.split('\n').map(t => ({ kind, text: t })) : []);
  if (typeof i.old_string === 'string' || typeof i.new_string === 'string') {
    return [...lines(i.old_string, '-'), ...lines(i.new_string, '+')];
  }
  if (Array.isArray(i.edits)) {
    return i.edits.flatMap((e: { old_string?: unknown; new_string?: unknown }) => [...lines(e.old_string, '-'), ...lines(e.new_string, '+')]);
  }
  if (typeof i.content === 'string') { return lines(i.content, '+'); }
  return null;
}

/** Groups tool names as VS Code's tools picker: built-in, then each MCP server's (mcp__server__tool). */
export function groupTools(tools: string[]): Array<{ group: string; tools: Array<{ name: string; label: string }> }> {
  const groups = new Map<string, Array<{ name: string; label: string }>>();
  for (const name of tools) {
    const mcp = /^mcp__(.+?)__(.+)$/.exec(name);
    const group = mcp ? mcp[1] : 'Built-in';
    if (!groups.has(group)) { groups.set(group, []); }
    groups.get(group)!.push({ name, label: mcp ? mcp[2] : name });
  }
  return [...groups].map(([group, list]) => ({ group, tools: list })).sort((a, b) => (a.group === 'Built-in' ? -1 : b.group === 'Built-in' ? 1 : a.group.localeCompare(b.group)));
}

/** The user messages after which Claude changed files (a restore point each), from the edits cards. */
export function restorePoints(list: ReadonlyArray<{ kind: string; userItemId?: string; files?: Array<{ status: string }> }>): Set<string> {
  const points = new Set<string>();
  for (const item of list) {
    if (item.kind === 'edits' && item.userItemId && item.files?.some(f => f.status === 'changed' || f.status === 'kept')) { points.add(item.userItemId); }
  }
  return points;
}
