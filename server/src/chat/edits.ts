// What Claude changed in a chat, for VS Code-style review and checkpoints. Before a file-editing tool runs (a
// PreToolUse hook the session registers, or failing that the tool call appearing in the stream), the file's content
// is saved once per turn. The panel then shows the turn's changed files with Keep and Undo, a diff against the
// saved content, and "restore to before this message", which puts back every file changed since.

import { existsSync } from 'node:fs';
import { readFile, rm, writeFile } from 'node:fs/promises';
import { isAbsolute, resolve } from 'node:path';

export const EDIT_TOOLS = new Set(['Edit', 'Write', 'MultiEdit', 'NotebookEdit']);

export interface ChangedFile {
  path: string;
  /** What the file held before (null: Claude created it). */
  original: string | null;
  status: 'changed' | 'kept' | 'undone';
  /**
   * Whether an edit to it ran. Claude Code runs the snapshot hook before asking for approval, so a denied (or
   * failed) edit leaves a snapshot of a file that did not change; only applied files are shown and restored.
   */
  applied: boolean;
}

export interface Turn {
  /** The user message that started the turn. */
  userItemId: string;
  files: Map<string, ChangedFile>;
}

const key = (path: string) => (process.platform === 'win32' ? path.toLowerCase() : path);

/** The file a tool call edits, absolute (relative paths are the chat folder's). */
export function editedPath(toolName: string, input: unknown, cwd: string | null): string | null {
  if (!EDIT_TOOLS.has(toolName)) { return null; }
  const i = (input ?? {}) as { file_path?: unknown; notebook_path?: unknown };
  const path = typeof i.file_path === 'string' ? i.file_path : typeof i.notebook_path === 'string' ? i.notebook_path : null;
  if (!path) { return null; }
  return isAbsolute(path) ? resolve(path) : resolve(cwd ?? '.', path);
}

export class EditTracker {
  readonly turns: Turn[] = [];

  startTurn(userItemId: string): void {
    this.turns.push({ userItemId, files: new Map() });
  }

  get current(): Turn | undefined {
    return this.turns[this.turns.length - 1];
  }

  /** Saves a file's content before its first edit this turn. True when it was newly saved. */
  async snapshot(path: string): Promise<boolean> {
    const turn = this.current;
    if (!turn || turn.files.has(key(path))) { return false; }
    // Claimed before reading, so a hook and the stream noticing the same edit save it once.
    const entry: ChangedFile = { path, original: null, status: 'changed', applied: false };
    turn.files.set(key(path), entry);
    entry.original = existsSync(path) ? await readFile(path, 'utf8').catch(() => null) : null;
    return true;
  }

  /** An edit to the file ran this turn (its tool succeeded). True when that is news. */
  applied(path: string): boolean {
    const file = this.current?.files.get(key(path));
    if (!file || file.applied) { return false; }
    file.applied = true;
    return true;
  }

  find(turnIndex: number, path: string): ChangedFile | undefined {
    return this.turns[turnIndex]?.files.get(key(path));
  }

  /** Puts a file back as it was before the turn (deleting it if Claude created it). */
  async undo(turnIndex: number, path: string): Promise<void> {
    const file = this.find(turnIndex, path);
    if (!file || !file.applied || file.status === 'undone') { return; }
    if (file.original === null) { await rm(file.path, { force: true }); } else { await writeFile(file.path, file.original); }
    file.status = 'undone';
  }

  keep(turnIndex: number, path: string): void {
    const file = this.find(turnIndex, path);
    if (file && file.status === 'changed') { file.status = 'kept'; }
  }

  /**
   * Restores every file changed since the turn started by `userItemId` (that turn included) to how it was before,
   * latest turns first so each file ends at its earliest saved content. Returns the paths restored.
   */
  async restoreTo(userItemId: string): Promise<string[]> {
    const from = this.turns.findIndex(t => t.userItemId === userItemId);
    if (from < 0) { return []; }
    const restored = new Set<string>();
    for (let t = this.turns.length - 1; t >= from; t--) {
      for (const file of this.turns[t].files.values()) {
        if (!file.applied) { continue; }
        if (file.original === null) { await rm(file.path, { force: true }); } else { await writeFile(file.path, file.original); }
        file.status = 'undone';
        restored.add(file.path);
      }
    }
    return [...restored];
  }

  /** The panel's view of a turn: its files and their state. */
  summary(turnIndex: number): Array<{ path: string; status: ChangedFile['status']; created: boolean }> {
    return [...(this.turns[turnIndex]?.files.values() ?? [])].filter(f => f.applied).map(f => ({ path: f.path, status: f.status, created: f.original === null }));
  }
}
