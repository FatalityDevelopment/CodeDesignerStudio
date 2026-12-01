// What you note on a game: labels, in the user layer (above every other, so your name always shows), and data formats
// (stretches shown as .word, .float... rows, see dataFormat.ts). They are kept as a file per game beside the console
// workspace (the .cdps2 file), in `labels/<serial>.json`, so they can go in git with it and be shared; with no console
// workspace open they are kept in the browser instead. Addresses are written in hex, one entry a line, so diffs read
// well.

import { computed, effect, signal, untracked } from '../../base/signals';
import { loadJson, saveJson } from '../../base/storage';
import { dirname, fs, joinPath } from '../../platform/fileSystem';
import { error as showError } from '../../platform/notifications';
import { description } from './consoleService';
import { activeWorkspace } from './consoleWorkspace';
import { DATA_KINDS, formatLength, type DataFormat, type DataKind } from './dataFormat';
import { createLabelSet, type Label, type LabelSetHandle } from './labels';

/** The folder beside the console workspace labels are kept in. */
export const LABELS_FOLDER = 'labels';

interface StoredLabel { space: string; address: string; name: string; kind?: Label['kind']; size?: number }
interface StoredFormat { space: string; address: string; length: number; kind: DataKind }

const hexAddress = (address: number) => `0x${address.toString(16).toUpperCase().padStart(8, '0')}`;
const byAddress = <T extends { space: string; address: number }>(list: ReadonlyArray<T>) =>
  [...list].sort((a, b) => a.space.localeCompare(b.space) || a.address - b.address);
const jsonList = (lines: string[]) => (lines.length ? `[\n${lines.join(',\n')}\n  ]` : '[]');

/** The file's text: a header, then one label a line in address order, then the data formats (when there are any). */
export function serializeLabels(labels: ReadonlyArray<Label>, game: string, formats: ReadonlyArray<DataFormat> = []): string {
  const labelLines = byAddress(labels).map(l => {
    const stored: StoredLabel = { space: l.space, address: hexAddress(l.address), name: l.name };
    if (l.kind) { stored.kind = l.kind; }
    if (l.size) { stored.size = l.size; }
    return `    ${JSON.stringify(stored)}`;
  });
  const formatLines = byAddress(formats).map(f => {
    const stored: StoredFormat = { space: f.space, address: hexAddress(f.address), length: f.length, kind: f.kind };
    return `    ${JSON.stringify(stored)}`;
  });
  const formatsPart = formatLines.length ? `,\n  "formats": ${jsonList(formatLines)}` : '';
  return `{\n  "game": ${JSON.stringify(game)},\n  "labels": ${jsonList(labelLines)}${formatsPart}\n}\n`;
}

const parseAddress = (value: unknown) =>
  (typeof value === 'string' ? Number.parseInt(value.replace(/^0x/i, ''), 16) : Number.NaN);

/** Labels from a file's text; entries that are not labels are skipped. */
export function parseLabels(text: string): Label[] {
  const data = JSON.parse(text) as { labels?: unknown };
  if (!Array.isArray(data.labels)) { return []; }
  const labels: Label[] = [];
  for (const entry of data.labels as Array<Partial<StoredLabel>>) {
    const address = parseAddress(entry.address);
    if (typeof entry.space !== 'string' || typeof entry.name !== 'string' || !entry.name || Number.isNaN(address)) { continue; }
    labels.push({ space: entry.space, address, name: entry.name, kind: entry.kind, size: entry.size, detail: 'your label' });
  }
  return labels;
}

/** Data formats from a file's text; entries that are not formats are skipped. */
export function parseFormats(text: string): DataFormat[] {
  const data = JSON.parse(text) as { formats?: unknown };
  if (!Array.isArray(data.formats)) { return []; }
  const kinds = new Set<string>(DATA_KINDS.map(k => k.kind));
  const formats: DataFormat[] = [];
  for (const entry of data.formats as Array<Partial<StoredFormat>>) {
    const address = parseAddress(entry.address);
    const length = entry.length;
    if (typeof entry.space !== 'string' || Number.isNaN(address) || typeof length !== 'number' || length <= 0
      || typeof entry.kind !== 'string' || !kinds.has(entry.kind)) { continue; }
    formats.push({ space: entry.space, address, length, kind: entry.kind });
  }
  return formats;
}

/** The labels and formats of the game loaded now. */
const current = signal<{ game: string; labels: Label[]; formats: DataFormat[] }>({ game: '', labels: [], formats: [] });
let set: LabelSetHandle | null = null;

/** Your data formats for the game loaded now. */
export const userFormats = computed(() => current().formats);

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

async function load(game: string): Promise<{ labels: Label[]; formats: DataFormat[] }> {
  const folder = workspaceDir();
  let text: string;
  if (!folder) { text = JSON.stringify(loadJson(`labels.${game}`, { labels: [], formats: [] })); }
  else {
    try { text = new TextDecoder().decode((await fs.read(filePath(folder, game))).bytes); }
    catch { return { labels: [], formats: [] }; } // no file yet
  }
  return { labels: parseLabels(text), formats: parseFormats(text) };
}

async function save(): Promise<void> {
  const { game, labels, formats } = current();
  const folder = workspaceDir();
  const text = serializeLabels(labels, game, formats);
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
  const now = current();
  const others = now.labels.filter(l => !(l.space === space && l.address === address));
  const labels = name.trim() ? [...others, { space, address, name: name.trim(), kind, detail: 'your label' }] : others;
  current.set({ ...now, labels });
  set?.update(labels);
  await save();
}

/** Shows the stretch at an address as data of a kind (replacing formats it overlaps), or as code again (`null`:
 *  removes the format covering the address). Saved at once. */
export async function setDataFormat(space: string, address: number, kind: DataKind | null): Promise<void> {
  const now = current();
  const covering = (f: DataFormat, start: number, end: number) => f.space === space && f.address < end && start < f.address + f.length;
  const formats = kind
    ? [...now.formats.filter(f => !covering(f, address, address + formatLength(kind))), { space, address, length: formatLength(kind), kind }]
    : now.formats.filter(f => !covering(f, address, address + 1));
  current.set({ ...now, formats });
  await save();
}

let following = false;

/** Loads your labels and formats for each game as it is loaded, and again when another console workspace opens. */
export function followUserLabels(): void {
  if (following) { return; }
  following = true;
  set = createLabelSet('user', 'user', 'your labels');
  effect(() => {
    const game = gameKey();
    workspaceDir();
    untracked(() => {
      void load(game).then(({ labels, formats }) => {
        if (gameKey() !== game) { return; } // another game since
        current.set({ game, labels, formats });
        set?.update(labels);
      });
    });
  });
}
