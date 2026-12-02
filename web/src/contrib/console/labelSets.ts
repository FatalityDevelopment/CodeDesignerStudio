// Your label sets for the game loaded now, as Code Designer keeps them: one file per set in `labels/<serial>/` beside
// the console workspace (the .cdps2 file), in Code Designer's label-set JSON, so sets move between the two tools and go
// in git. The folder is watched: a set edited by hand, by git or by the AI shows at once. With no console workspace
// open the sets are kept in the browser. Data formats (dataFormat.ts) are kept beside them, in
// `labels/<serial>.formats.json`.
//
// Each set's root labels go to the label index (labels.ts) in the user layer, or the OS layer for Code Designer's
// system sets; members, whose addresses are found at run time, are added by liveLabels.ts.

import { computed, effect, signal, untracked } from '../../base/signals';
import { toDisposable, type Disposable } from '../../base/disposable';
import { loadJson, saveJson } from '../../base/storage';
import { basename, dirname, fs, joinPath, watchFolder } from '../../platform/fileSystem';
import { error as showError } from '../../platform/notifications';
import { description } from './consoleService';
import { activeWorkspace } from './consoleWorkspace';
import { DATA_KINDS, formatLength, type DataFormat, type DataKind } from './dataFormat';
import { createLabelSet, type Label, type LabelSetHandle } from './labels';
import { LABELS_README } from './labelsGuide';
import {
  displayName, hexAddress, parseLabelSet, serializeLabelSet, setSpace, typeOf, type LabelEntry, type LabelSetData,
} from './labelModel';

/** The folder beside the console workspace labels are kept in. */
export const LABELS_FOLDER = 'labels';
/** The set labels go in when none has been chosen. */
export const DEFAULT_SET = 'user';
/** The space labels you add are in, and every set's unless it says otherwise (Code Designer's IOP sets are IOP
 *  RAM's: labelModel's setSpace). */
export const LABEL_SPACE = 'ee';

interface GameLabels { game: string; sets: LabelSetData[]; formats: DataFormat[] }

const current = signal<GameLabels>({ game: '', sets: [], formats: [] });

/** The label sets of the game loaded now. */
export const labelSets = computed(() => current().sets);
/** Your data formats for the game loaded now. */
export const userFormats = computed(() => current().formats);
/** The game the sets are for (its serial, or "unknown"). */
export const labelGame = computed(() => current().game);

/** Every set's root entries by space and address (the first set, by name, wins where two name one address). */
const entriesBySpace = computed(() => {
  const spaces = new Map<string, Map<number, { entry: LabelEntry; set: string }>>();
  for (const set of current().sets) {
    const space = setSpace(set);
    let map = spaces.get(space);
    if (!map) { map = new Map(); spaces.set(space, map); }
    for (const entry of set.entries) {
      if (entry.parentAddress || entry.address.includes(':')) { continue; }
      const address = Number.parseInt(entry.address.replace(/^0x/i, ''), 16);
      if (!Number.isNaN(address) && !map.has(address)) { map.set(address, { entry, set: set.setName }); }
    }
  }
  return spaces;
});

/** The set entry at an address of a space (as the label index keys it: IOP RAM's addresses without their mirrors). */
export function entryAt(space: string, address: number): { entry: LabelEntry; set: string } | undefined {
  return entriesBySpace().get(space)?.get(address);
}

/** The sets whose addresses are the EE's: the ones live members, values and scripts' `:refs` use. */
export const eeSets = computed(() => current().sets.filter(s => setSpace(s) === LABEL_SPACE));

/** What the listing says about a function from its label: "(a0=playerPtr, a1=flags) → v0=result". */
export function signatureOf(e: Pick<LabelEntry, 'argRegs' | 'returnRegs'>): string {
  const args = e.argRegs?.length ? `(${e.argRegs.join(', ')})` : '';
  const rets = e.returnRegs?.length ? `→ ${e.returnRegs.join(', ')}` : '';
  return [args, rets].filter(Boolean).join(' ');
}

/** The set Add Label writes to: the one chosen in the Label Manager (kept per game), or "user". */
export const activeSetName = signal<string>(DEFAULT_SET);

/** The game labels are kept for: its serial, or "unknown" when the target names none. */
function gameKey(): string {
  return description()?.game?.serial || 'unknown';
}

/** The console workspace's labels folder; null with none open. */
function labelsDir(): string | null {
  const active = activeWorkspace();
  return active ? joinPath(dirname(active.path), LABELS_FOLDER) : null;
}

/** The folder holding the current game's label sets (`labels/<serial>`); null with no workspace open. */
export function gameLabelsFolder(): string | null {
  const dir = labelsDir();
  return dir ? joinPath(dir, current().game) : null;
}

/** A file name for a set: its name with the characters Windows refuses replaced. */
export function setFileName(setName: string): string {
  return `${setName.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '_').trim() || DEFAULT_SET}.json`;
}

// ── Reading and writing ─────────────────────────────────────────────────────────────────────────────────────────────

const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const encode = (text: string) => new TextEncoder().encode(text);

/** Studio's first label file (labels/<serial>.json: flat labels and formats), read into a "user" set. */
function legacy(text: string, game: string): { set: LabelSetData; formats: DataFormat[] } {
  const data = JSON.parse(text) as { labels?: Array<{ address?: string; name?: string; kind?: string }>; formats?: Array<{ address?: string; length?: number; kind?: string }> };
  const entries: LabelEntry[] = (data.labels ?? []).filter(l => l.address && l.name)
    .map(l => ({ address: l.address!, name: l.name!, type: l.kind === 'function' ? 'Function' : undefined }));
  const kinds = new Set<string>(DATA_KINDS.map(k => k.kind));
  const formats = (data.formats ?? []).filter(f => f.address && f.length && f.kind && kinds.has(f.kind))
    .map(f => ({ space: LABEL_SPACE, address: Number.parseInt(f.address!.replace(/^0x/i, ''), 16), length: f.length!, kind: f.kind as DataKind }));
  return { set: { setName: DEFAULT_SET, gameId: game, isBuiltIn: false, isSystem: false, entries }, formats };
}

async function readFolder(dir: string, game: string): Promise<{ sets: LabelSetData[]; formats: DataFormat[] }> {
  const sets: LabelSetData[] = [];
  const folder = joinPath(dir, game);
  try {
    for (const entry of await fs.list(folder)) {
      if (entry.type === 'directory' || !entry.name.toLowerCase().endsWith('.json')) { continue; }
      try { sets.push(parseLabelSet(decode((await fs.read(joinPath(folder, entry.name))).bytes), entry.name.replace(/\.json$/i, ''))); }
      catch (err) { showError(`Label set ${entry.name} could not be read: ${(err as Error).message}`); }
    }
  } catch { /* no sets yet */ }
  let formats: DataFormat[] = [];
  try { formats = parseFormats(decode((await fs.read(joinPath(dir, `${game}.formats.json`))).bytes)); } catch { /* none */ }
  // Move Studio's first file into a set.
  try {
    const old = joinPath(dir, `${game}.json`);
    const moved = legacy(decode((await fs.read(old)).bytes), game);
    if (!sets.some(s => s.setName === DEFAULT_SET)) { sets.push(moved.set); await writeSet(dir, game, moved.set); }
    if (!formats.length && moved.formats.length) { formats = moved.formats; await writeFormats(dir, game, formats); }
    await fs.delete(old);
  } catch { /* nothing to move */ }
  return { sets: sets.sort((a, b) => a.setName.localeCompare(b.setName)), formats };
}

/** Writes we made, so the folder watch does not read them back as someone else's. */
const ownWrites = new Map<string, number>();

/** Writes the assistant's guide (labels/README.md) into a labels folder that has none. */
async function ensureGuide(dir: string): Promise<void> {
  const path = joinPath(dir, 'README.md');
  try { await fs.read(path); return; } catch { /* missing: write it */ }
  ownWrites.set(basename(path).toLowerCase(), Date.now());
  await fs.write(path, encode(LABELS_README), { create: true }).catch(() => {});
}

async function writeSet(dir: string, game: string, set: LabelSetData): Promise<void> {
  await fs.mkdir(joinPath(dir, game)).catch(() => {});
  await ensureGuide(dir);
  const path = joinPath(dir, game, setFileName(set.setName));
  ownWrites.set(basename(path).toLowerCase(), Date.now());
  await fs.write(path, encode(serializeLabelSet({ ...set, gameId: set.gameId ?? game })), { create: true });
}

async function writeFormats(dir: string, game: string, formats: DataFormat[]): Promise<void> {
  await fs.mkdir(dir).catch(() => {});
  await ensureGuide(dir);
  const path = joinPath(dir, `${game}.formats.json`);
  ownWrites.set(basename(path).toLowerCase(), Date.now());
  await fs.write(path, encode(serializeFormats(formats, game)), { create: true });
}

/** Data formats from their file's text; entries that are not formats are skipped. */
export function parseFormats(text: string): DataFormat[] {
  const data = JSON.parse(text) as { formats?: unknown };
  const kinds = new Set<string>(DATA_KINDS.map(k => k.kind));
  const formats: DataFormat[] = [];
  for (const f of Array.isArray(data.formats) ? data.formats as Array<Record<string, unknown>> : []) {
    const address = typeof f.address === 'string' ? Number.parseInt(f.address.replace(/^0x/i, ''), 16) : Number.NaN;
    if (typeof f.space !== 'string' || Number.isNaN(address) || typeof f.length !== 'number' || f.length <= 0 || typeof f.kind !== 'string' || !kinds.has(f.kind)) { continue; }
    formats.push({ space: f.space, address, length: f.length, kind: f.kind as DataKind });
  }
  return formats;
}

/** The formats file: one format a line, in address order. */
export function serializeFormats(formats: ReadonlyArray<DataFormat>, game: string): string {
  const lines = [...formats].sort((a, b) => a.space.localeCompare(b.space) || a.address - b.address)
    .map(f => `    ${JSON.stringify({ space: f.space, address: hexAddress(f.address), length: f.length, kind: f.kind })}`);
  return `{\n  "game": ${JSON.stringify(game)},\n  "formats": ${lines.length ? `[\n${lines.join(',\n')}\n  ]` : '[]'}\n}\n`;
}

/** Saves the game's sets and formats where they are kept. */
async function persist(changedSets: string[], formatsChanged: boolean): Promise<void> {
  const { game, sets, formats } = current();
  const dir = labelsDir();
  if (!dir) { saveJson(`labelSets.${game}`, { sets, formats }); return; }
  try {
    for (const name of changedSets) {
      const set = sets.find(s => s.setName === name);
      if (set) { await writeSet(dir, game, set); }
    }
    if (formatsChanged) { await writeFormats(dir, game, formats); }
  } catch (err) {
    showError(`Your labels could not be saved: ${(err as Error).message}`);
  }
}

async function load(game: string): Promise<{ sets: LabelSetData[]; formats: DataFormat[] }> {
  const dir = labelsDir();
  if (!dir) { return loadJson<{ sets: LabelSetData[]; formats: DataFormat[] }>(`labelSets.${game}`, { sets: [], formats: [] }); }
  return readFolder(dir, game);
}

// ── Changing sets ───────────────────────────────────────────────────────────────────────────────────────────────────

function mutate(fn: (sets: LabelSetData[]) => LabelSetData[], changed: string[]): Promise<void> {
  const now = current();
  current.set({ ...now, sets: fn(now.sets).sort((a, b) => a.setName.localeCompare(b.setName)) });
  return persist(changed, false);
}

/** The set Add Label writes to (one of your EE sets), made when it does not exist yet. */
function activeSet(sets: LabelSetData[]): LabelSetData {
  return sets.find(s => s.setName === activeSetName() && !s.isSystem && !s.isBuiltIn && setSpace(s) === LABEL_SPACE)
    ?? sets.find(s => s.setName === DEFAULT_SET && setSpace(s) === LABEL_SPACE)
    ?? { setName: DEFAULT_SET, gameId: current().game, isBuiltIn: false, isSystem: false, entries: [] };
}

/** Adds an entry to a set, or replaces the one at its address. */
export function putEntry(setName: string, entry: LabelEntry): Promise<void> {
  return mutate(sets => {
    const set = sets.find(s => s.setName === setName) ?? { setName, gameId: current().game, isBuiltIn: false, isSystem: false, entries: [] };
    const next = { ...set, entries: [...set.entries.filter(e => e.address !== entry.address), entry] };
    return [...sets.filter(s => s.setName !== setName), next];
  }, [setName]);
}

/** Removes an entry and every member below it. */
export function deleteEntry(setName: string, address: string): Promise<void> {
  return mutate(sets => sets.map(s => (s.setName !== setName ? s
    : { ...s, entries: s.entries.filter(e => e.address !== address && !e.address.startsWith(`${address}:`)) })), [setName]);
}

/** Makes a new, empty set (and makes it the one labels go in). */
export async function createSet(setName: string): Promise<void> {
  if (current().sets.some(s => s.setName === setName)) { throw new Error(`There is already a set named ${setName}.`); }
  await mutate(sets => [...sets, { setName, gameId: current().game, isBuiltIn: false, isSystem: false, entries: [] }], [setName]);
  chooseSet(setName);
}

/** Renames a set (and its file). */
export async function renameSet(from: string, to: string): Promise<void> {
  if (current().sets.some(s => s.setName === to)) { throw new Error(`There is already a set named ${to}.`); }
  const dir = labelsDir();
  await mutate(sets => sets.map(s => (s.setName === from ? { ...s, setName: to } : s)), [to]);
  if (dir) { await fs.delete(joinPath(dir, current().game, setFileName(from))).catch(() => {}); }
  if (activeSetName() === from) { chooseSet(to); }
}

/** Deletes a set and its file. */
export async function deleteSet(setName: string): Promise<void> {
  const dir = labelsDir();
  await mutate(sets => sets.filter(s => s.setName !== setName), []);
  if (dir) { await fs.delete(joinPath(dir, current().game, setFileName(setName))).catch(() => {}); }
  if (activeSetName() === setName) { chooseSet(DEFAULT_SET); }
}

/** Adds a set from Code Designer's JSON (an exported set or one from its snapshots folder). Returns its name. */
export async function importSet(text: string, fallbackName: string): Promise<string> {
  const set = parseLabelSet(text, fallbackName);
  let name = set.setName;
  for (let k = 2; current().sets.some(s => s.setName === name); k++) { name = `${set.setName} (${k})`; }
  await mutate(sets => [...sets, { ...set, setName: name, isBuiltIn: false, gameId: set.gameId ?? current().game }], [name]);
  return name;
}

/** Chooses the set Add Label writes to. */
export function chooseSet(setName: string): void {
  activeSetName.set(setName);
  saveJson(`labelSets.active.${current().game}`, { name: setName });
}

/** Your label at an address in the set labels go in, if you gave one. */
export function userLabelAt(space: string, address: number): LabelEntry | undefined {
  if (space !== LABEL_SPACE) { return undefined; }
  const key = hexAddress(address);
  return activeSet(current().sets).entries.find(e => !e.parentAddress && e.address.toUpperCase() === key.toUpperCase());
}

/** Names an address in the set labels go in, or removes the name when `name` is empty. */
export async function setUserLabel(space: string, address: number, name: string, type?: LabelEntry['type'], comment?: string): Promise<void> {
  if (space !== LABEL_SPACE) { showError('Labels are kept for EE addresses.'); return; }
  const set = activeSet(current().sets);
  const existing = userLabelAt(space, address);
  if (!name.trim()) { if (existing) { await deleteEntry(set.setName, existing.address); } return; }
  await putEntry(set.setName, {
    ...(existing ?? { address: hexAddress(address) }), name: name.trim(), type: type ?? existing?.type,
    comment: comment === undefined ? existing?.comment : comment.trim() || undefined,
  });
}

/** Shows the stretch at an address as data of a kind (replacing formats it overlaps), or as code again (`null`). */
export async function setDataFormat(space: string, address: number, kind: DataKind | null): Promise<void> {
  const now = current();
  const covering = (f: DataFormat, start: number, end: number) => f.space === space && f.address < end && start < f.address + f.length;
  const formats = kind
    ? [...now.formats.filter(f => !covering(f, address, address + formatLength(kind))), { space, address, length: formatLength(kind), kind }]
    : now.formats.filter(f => !covering(f, address, address + 1));
  current.set({ ...now, formats });
  await persist([], true);
}

// ── Following the game ──────────────────────────────────────────────────────────────────────────────────────────────

/** A set's root labels as the label index takes them. */
export function indexLabels(set: LabelSetData): Label[] {
  const byAddress = new Map(set.entries.map(e => [e.address, e]));
  const space = setSpace(set);
  const labels: Label[] = [];
  for (const e of set.entries) {
    if (e.hidden || e.parentAddress || e.address.includes(':')) { continue; }
    const address = Number.parseInt(e.address.replace(/^0x/i, ''), 16);
    if (Number.isNaN(address)) { continue; }
    const type = typeOf(e);
    labels.push({
      space, address, name: displayName(e, byAddress), detail: e.comment || `${set.setName}`,
      kind: type === 'Function' ? 'function' : type === 'Address' ? 'label' : 'data',
    });
  }
  return labels;
}

const handles = new Map<string, LabelSetHandle>();

function showSets(sets: LabelSetData[]): void {
  for (const [name, handle] of handles) {
    if (!sets.some(s => s.setName === name)) { handle.dispose(); handles.delete(name); }
  }
  for (const set of sets) {
    let handle = handles.get(set.setName);
    if (!handle) {
      handle = createLabelSet(`set:${set.setName}`, set.isSystem || set.isBuiltIn ? 'os' : 'user', set.setName);
      handles.set(set.setName, handle);
    }
    handle.update(indexLabels(set));
  }
}

let following = false;

/** Loads the label sets for each game as it is loaded, again when another console workspace opens, and again when a
 *  file in the game's labels folder changes. */
export function followLabelSets(): Disposable {
  if (following) { return toDisposable(() => {}); }
  following = true;
  let watch: Disposable | null = null;
  let reload: ReturnType<typeof setTimeout> | undefined;
  const refresh = (game: string) => void load(game).then(({ sets, formats }) => {
    if (gameKey() !== game) { return; } // another game since
    current.set({ game, sets, formats });
    // A folder of sets (made here, by Code Designer or by hand) gets the guide.
    const dir = labelsDir();
    if (dir && sets.length) { void ensureGuide(dir); }
    activeSetName.set(loadJson<{ name: string }>(`labelSets.active.${game}`, { name: DEFAULT_SET }).name);
  });
  effect(() => {
    const game = gameKey();
    const dir = labelsDir();
    untracked(() => {
      refresh(game);
      watch?.dispose();
      watch = dir ? watchFolder(dir, changes => {
        // Our own writes come back as changes too; only someone else's are read again.
        const theirs = changes.some(c => {
          const own = ownWrites.get(basename(c.path).toLowerCase());
          return !own || Date.now() - own > 1500;
        });
        if (!theirs) { return; }
        clearTimeout(reload);
        reload = setTimeout(() => refresh(game), 300);
      }) : null;
    });
  });
  effect(() => { const sets = labelSets(); untracked(() => showSets(sets)); });
  return toDisposable(() => { watch?.dispose(); });
}
