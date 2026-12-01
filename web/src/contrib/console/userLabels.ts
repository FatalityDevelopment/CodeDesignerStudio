// Labels you give, in the user layer (above every other, so your name always shows). They are kept as a file per game
// beside the console workspace (the .cdps2 file), in `labels/<serial>.json`, so they can go in git with it and be
// shared; with no console workspace open they are kept in the browser instead. Addresses are written in hex, one
// label a line, so diffs read well.

import { effect, signal, untracked } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { dirname, fs, joinPath } from '../../platform/fileSystem';
import { error as showError } from '../../platform/notifications';
import { description } from './consoleService';
import { activeWorkspace } from './consoleWorkspace';
import { createLabelSet, type Label, type LabelSetHandle } from './labels';

/** The folder beside the console workspace labels are kept in. */
export const LABELS_FOLDER = 'labels';

interface StoredLabel { space: string; address: string; name: string; kind?: Label['kind']; size?: number }

/** The file's text: a header, then one label a line in address order. */
export function serializeLabels(labels: ReadonlyArray<Label>, game: string): string {
  const sorted = [...labels].sort((a, b) => a.space.localeCompare(b.space) || a.address - b.address);
  const lines = sorted.map(l => {
    const stored: StoredLabel = { space: l.space, address: `0x${l.address.toString(16).toUpperCase().padStart(8, '0')}`, name: l.name };
    if (l.kind) { stored.kind = l.kind; }
    if (l.size) { stored.size = l.size; }
    return `    ${JSON.stringify(stored)}`;
  });
  const list = lines.length ? `[\n${lines.join(',\n')}\n  ]` : '[]';
  return `{\n  "game": ${JSON.stringify(game)},\n  "labels": ${list}\n}\n`;
}

/** Labels from a file's text; entries that are not labels are skipped. */
export function parseLabels(text: string): Label[] {
  const data = JSON.parse(text) as { labels?: unknown };
  if (!Array.isArray(data.labels)) { return []; }
  const labels: Label[] = [];
  for (const entry of data.labels as Array<Partial<StoredLabel>>) {
    const address = typeof entry.address === 'string' ? Number.parseInt(entry.address.replace(/^0x/i, ''), 16) : Number.NaN;
    if (typeof entry.space !== 'string' || typeof entry.name !== 'string' || !entry.name || Number.isNaN(address)) { continue; }
    labels.push({ space: entry.space, address, name: entry.name, kind: entry.kind, size: entry.size, detail: 'your label' });
  }
  return labels;
}

/** The labels of the game loaded now, and where they are kept. */
const current = signal<{ game: string; labels: Label[] }>({ game: '', labels: [] });
let set: LabelSetHandle | null = null;

/** The game labels are kept for: its serial, or "unknown" when the target names none. */
function gameKey(): string {
  return description()?.game?.serial || 'unknown';
}

/** The console workspace's folder, where its labels folder is; null with none open. */
function workspaceDir(): string | null {
  const active = activeWorkspace();
  return active ? dirname(active.path) : null;
}

function filePath(folder: string, game: string): string {
  return joinPath(folder, LABELS_FOLDER, `${game}.json`);
}

async function load(game: string): Promise<Label[]> {
  const folder = workspaceDir();
  if (!folder) { return parseLabels(JSON.stringify(loadJson(`labels.${game}`, { labels: [] }))); }
  try {
    const { bytes } = await fs.read(filePath(folder, game));
    return parseLabels(new TextDecoder().decode(bytes));
  } catch {
    return []; // no file yet
  }
}

async function save(game: string, labels: Label[]): Promise<void> {
  const folder = workspaceDir();
  const text = serializeLabels(labels, game);
  if (!folder) { saveJson(`labels.${game}`, JSON.parse(text)); return; }
  try {
    await fs.mkdir(joinPath(folder, LABELS_FOLDER)).catch(() => {});
    await fs.write(filePath(folder, game), new TextEncoder().encode(text), { create: true });
  } catch (err) {
    showError(`Your labels could not be saved: ${(err as Error).message}`);
  }
}

/** Your label at an address, if you gave one. */
export function userLabelAt(space: string, address: number): Label | undefined {
  return current().labels.find(l => l.space === space && l.address === address);
}

/** Names an address, or removes your name for it when `name` is empty. Saved at once. */
export async function setUserLabel(space: string, address: number, name: string, kind?: Label['kind']): Promise<void> {
  const { game, labels } = current();
  const others = labels.filter(l => !(l.space === space && l.address === address));
  const next = name.trim() ? [...others, { space, address, name: name.trim(), kind, detail: 'your label' }] : others;
  current.set({ game, labels: next });
  set?.update(next);
  await save(game, next);
}

let following = false;

/** Loads the labels for each game as it is loaded, and again when another console workspace opens. */
export function followUserLabels(): void {
  if (following) { return; }
  following = true;
  set = createLabelSet('user', 'user', 'your labels');
  effect(() => {
    const game = gameKey();
    workspaceDir();
    untracked(() => {
      void load(game).then(labels => {
        if (gameKey() !== game) { return; } // another game since
        current.set({ game, labels });
        set?.update(labels);
      });
    });
  });
}
