// The game's cheat lists: `cheats/<serial>/<list>.json` beside the console workspace (in the browser's storage with
// none open), watched so a list edited by hand or by an assistant shows at once. PS2 cheats compile through the
// emulator's CDS compiler (cdsEditor.ts); other consoles' cheats are plain codes in any of their pack's cheat formats,
// converted to the one their emulator's engine runs (Describe.cheat_formats), or, on a console with a CDS dialect of
// its own (the DS), a script its emulator compiles. Either is sent once (memory writes) or to the emulator's own cheat
// engine (Cheats.Add, one cheat per list, applied every frame).

import { computed, effect, signal, untracked } from '../../base/signals';
import { toDisposable, type Disposable } from '../../base/disposable';
import { loadJson, saveJson } from '../../base/storage';
import { basename, dirname, fs, joinPath, watchFolder } from '../../platform/fileSystem';
import { error as showError } from '../../platform/notifications';
import { cheatFormats, convertCheats, detectCheatFormat, type CheatFormat } from '../../platform/cheats';
import { CDS_DIALECTS, hasCds, looksLikeScript } from './cdsDialects';
import { compileCds, consoleOfScript } from './cdsEditor';
import type { CdsResult } from './cdsLanguage';
import { toBase64 } from './cdp';
import { codeText, parseCodeText, engineName, onceWrites, parseCheatList, serializeCheatList, type Cheat, type CheatList, type Code } from './cheatModel';
import { cdp, description } from './consoleService';
import { activeWorkspace } from './consoleWorkspace';

export const CHEATS_FOLDER = 'cheats';

/** A list and the file it is kept in (its name without `.json`). */
export interface ListFile { file: string; list: CheatList }

const state = signal<{ game: string; lists: ListFile[] }>({ game: '', lists: [] });
export const cheatLists = computed(() => state().lists);
export const cheatGame = computed(() => state().game);
/** The list the manager shows, by file. */
export const activeList = signal<string>('');

function gameKey(): string {
  return description()?.game?.serial || 'unknown';
}

function cheatsDir(): string | null {
  const active = activeWorkspace();
  return active ? joinPath(dirname(active.path), CHEATS_FOLDER) : null;
}

/** The workspace folder, where scripts' includes are found from. */
export function scriptFolder(): string | undefined {
  const active = activeWorkspace();
  return active ? dirname(active.path) : undefined;
}

export function fileNameFor(title: string): string {
  return title.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '_').trim() || 'cheats';
}

const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const encode = (text: string) => new TextEncoder().encode(text);
const ownWrites = new Map<string, number>();

async function readLists(game: string): Promise<ListFile[]> {
  const dir = cheatsDir();
  if (!dir) { return loadJson<{ lists: ListFile[] }>(`cheatLists.${game}`, { lists: [] }).lists; }
  const folder = joinPath(dir, game);
  const lists: ListFile[] = [];
  try {
    for (const entry of await fs.list(folder)) {
      if (entry.type === 'directory' || !entry.name.toLowerCase().endsWith('.json')) { continue; }
      const file = entry.name.replace(/\.json$/i, '');
      try { lists.push({ file, list: parseCheatList(decode((await fs.read(joinPath(folder, entry.name))).bytes), file) }); }
      catch (err) { showError(`Cheat list ${entry.name} could not be read: ${(err as Error).message}`); }
    }
  } catch { /* none yet */ }
  return lists.sort((a, b) => a.list.title.localeCompare(b.list.title));
}

async function writeList(game: string, entry: ListFile): Promise<void> {
  const dir = cheatsDir();
  if (!dir) { saveJson(`cheatLists.${game}`, { lists: state().lists }); return; }
  await fs.mkdir(dir).catch(() => {});
  await fs.mkdir(joinPath(dir, game)).catch(() => {});
  const path = joinPath(dir, game, `${entry.file}.json`);
  ownWrites.set(basename(path).toLowerCase(), Date.now());
  await fs.write(path, encode(serializeCheatList({ ...entry.list, game: entry.list.game ?? game })), { create: true });
}

const pendingWrites = new Map<string, ReturnType<typeof setTimeout>>();

/** Replaces a list (by file) and saves it a moment later, so typing does not write on every key. */
export function putList(file: string, list: CheatList): void {
  const { game, lists } = state();
  const next = lists.some(l => l.file === file) ? lists.map(l => (l.file === file ? { file, list } : l)) : [...lists, { file, list }];
  state.set({ game, lists: next });
  clearTimeout(pendingWrites.get(file));
  pendingWrites.set(file, setTimeout(() => {
    pendingWrites.delete(file);
    writeList(game, { file, list }).catch(err => showError(`The cheat list could not be saved: ${(err as Error).message}`));
  }, 400));
}

export function createList(title: string): string {
  const taken = new Set(state().lists.map(l => l.file.toLowerCase()));
  let file = fileNameFor(title);
  for (let n = 2; taken.has(file.toLowerCase()); n++) { file = `${fileNameFor(title)} ${n}`; }
  putList(file, { title, game: state().game, cheats: [] });
  activeList.set(file);
  return file;
}

export async function deleteList(file: string): Promise<void> {
  const { game, lists } = state();
  state.set({ game, lists: lists.filter(l => l.file !== file) });
  const dir = cheatsDir();
  if (!dir) { saveJson(`cheatLists.${game}`, { lists: state().lists }); return; }
  const path = joinPath(dir, game, `${file}.json`);
  ownWrites.set(basename(path).toLowerCase(), Date.now());
  await fs.delete(path).catch(() => {});
}

/** Adds cheats to a list (the active one, or a new "Cheats" list when there is none). */
export function addCheats(cheats: Cheat[], file = activeList()): void {
  let target = state().lists.find(l => l.file === file);
  if (!target) {
    const created = createList('Cheats');
    target = state().lists.find(l => l.file === created)!;
  }
  putList(target.file, { ...target.list, cheats: [...target.list.cheats, ...cheats] });
}

/** Loads each game's lists as it boots, again when the workspace changes or the folder changes on disk. */
export function followCheatLists(): Disposable {
  let watch: Disposable | null = null;
  let reload: ReturnType<typeof setTimeout> | undefined;
  const refresh = (game: string) => void readLists(game).then(lists => {
    if (gameKey() !== game) { return; }
    state.set({ game, lists });
    const remembered = loadJson<{ file: string }>(`cheatLists.active.${game}`, { file: '' }).file;
    activeList.set(lists.some(l => l.file === remembered) ? remembered : lists[0]?.file ?? '');
  });
  const stop = effect(() => {
    const game = gameKey();
    const dir = cheatsDir();
    untracked(() => {
      refresh(game);
      watch?.dispose();
      watch = dir ? watchFolder(dir, changes => {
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
  const remember = effect(() => {
    const file = activeList();
    const game = untracked(() => state().game);
    if (file && game) { saveJson(`cheatLists.active.${game}`, { file }); }
  });
  return toDisposable(() => { stop.destroy(); remember.destroy(); watch?.dispose(); });
}

// ── Compiling and sending ───────────────────────────────────────────────────────────────────────────────────────────

/** Whether the connected console's cheats are Code Designer Script (the PS2's); other consoles' are plain codes. */
export function usesCds(): boolean {
  const id = description()?.system.id;
  return !id || id === 'ps2';
}

/** The format codes go to the cheat engine in, as the engine names it ("nds-ar") and as Studio's packs do: for the
 *  PS2 ps2-raw; for others the engine's first format Studio can write, preferring one that is not raw (it says more). */
export function engineFormat(): { engine: string; studio?: CheatFormat } {
  const d = description();
  if (usesCds() || !d) { return { engine: 'ps2-raw' }; }
  const known = d.cheat_formats
    .map(engine => ({ engine, studio: cheatFormats(d.system.id).find(f => f.id === engine.replace('-', '.')) }))
    .filter(x => x.studio);
  return known.find(x => !x.studio!.raw) ?? known[0] ?? { engine: d.cheat_formats[0] ?? '' };
}

const CODE_LINE = /^\s*([0-9a-f]{8})[\s:]+([0-9a-f]{8})\s*$/i;

/** Plain codes as a compile result: read in whichever of the console's formats they are in, written in the
 *  engine's format. A line that cannot be converted is the result's error. */
export function compilePlain(source: string): CdsResult {
  const d = description();
  const consoleId = d?.system.id ?? '';
  const fail = (message: string, line = 1): CdsResult =>
    ({ errors: true, diagnostics: [{ severity: 'error', code: null, line, column: 1, message }] });
  const target = engineFormat().studio ?? cheatFormats(consoleId).find(f => f.raw);
  if (!target) { return fail(`Studio has no cheat code formats for ${d?.system.name ?? 'this console'} (is its pack enabled?).`); }
  const from = detectCheatFormat(source, consoleId) ?? target;
  let text: string;
  try { text = convertCheats(source, from, target); }
  catch (err) {
    const message = (err as Error).message;
    const at = /^Line (\d+): ([\s\S]*)$/.exec(message);
    return fail(`${from.name}: ${at ? at[2] : message}`, at ? Number(at[1]) : 1);
  }
  const codes: NonNullable<CdsResult['codes']> = [];
  text.split(/\r?\n/).forEach((line, i) => {
    const m = CODE_LINE.exec(line);
    if (m) { codes.push({ code: m[1].toUpperCase(), value: m[2].toUpperCase(), line: i + 1 }); }
  });
  return { errors: false, diagnostics: [], codes };
}

/** A script's codes in the format the connected console's engine runs: the DS's compiler writes Action Replay codes,
 *  converted when the engine takes another of the pack's formats. */
export function inEngineFormat(result: CdsResult, consoleId: string): CdsResult {
  const dialect = CDS_DIALECTS[consoleId];
  const { engine, studio } = engineFormat();
  if (result.errors || !dialect || usesCds() || !studio || engine === dialect.format || !result.codes?.length) { return result; }
  const from = cheatFormats(consoleId).find(f => f.id === dialect.format.replace('-', '.'));
  if (!from) { return result; }
  const lines = result.codes;
  try {
    const text = convertCheats(lines.map(c => `${c.code} ${c.value}`).join('\n'), from, studio);
    const codes = text.split(/\r?\n/).map(l => CODE_LINE.exec(l)).filter(m => !!m)
      .map((m, i) => ({ code: m[1].toUpperCase(), value: m[2].toUpperCase(), line: lines[Math.min(i, lines.length - 1)].line }));
    return { ...result, codes };
  } catch (err) {
    const message = `The codes could not be written as ${studio.name}: ${(err as Error).message}`;
    return { ...result, errors: true, diagnostics: [...result.diagnostics, { severity: 'error', code: null, line: 1, column: 1, message }] };
  }
}

/** Whether a cheat's source is a script for the connected console's emulator rather than plain codes. */
export function isScriptCheat(source: string): boolean {
  return usesCds() || (hasCds(description()?.system.id) && looksLikeScript(source));
}

/** Compiles a script (from `path`, for its includes), its codes in the connected engine's format. */
export async function compileScript(source: string, path: string | undefined): Promise<CdsResult> {
  const consoleId = consoleOfScript(source);
  return inEngineFormat(await compileCds(source, path, 'compile', consoleId), consoleId);
}

/** Compiles by source, so unchanged cheats are not compiled again. */
const compiled = new Map<string, Promise<CdsResult>>();

export function compileCheat(cheat: Pick<Cheat, 'source'>): Promise<CdsResult> {
  if (!isScriptCheat(cheat.source)) { return Promise.resolve(compilePlain(cheat.source)); }
  const key = `${description()?.system.id ?? ''}\n${scriptFolder() ?? ''}\n${cheat.source}`;
  let result = compiled.get(key);
  if (!result) {
    result = compileScript(cheat.source, scriptFolder() ? joinPath(scriptFolder()!, 'cheat.cds') : undefined);
    result.catch(() => compiled.delete(key));
    compiled.set(key, result);
    if (compiled.size > 500) { compiled.delete(compiled.keys().next().value!); }
  }
  return result;
}

/** The codes of a list's ticked cheats, or the cheats that did not compile. */
export async function listCodes(list: CheatList): Promise<{ codes: Code[]; failed: Array<{ cheat: Cheat; result: CdsResult }> }> {
  const codes: Code[] = [];
  const failed: Array<{ cheat: Cheat; result: CdsResult }> = [];
  for (const cheat of list.cheats.filter(c => c.enabled && c.source.trim())) {
    const result = await compileCheat(cheat);
    if (result.errors) { failed.push({ cheat, result }); continue; }
    codes.push(...(result.codes ?? []).map(parseCodeText));
  }
  return { codes, failed };
}

/** Sends a list's ticked cheats to the emulator's cheat engine (replacing what it held for the list), or removes
 *  them when none is ticked. */
export async function sendToEngine(list: CheatList, codes: Code[]): Promise<void> {
  const name = engineName(list);
  if (!codes.length) {
    await cdp('Cheats', 'Remove', { id: name }).catch(() => {});
    return;
  }
  const code = codes.map(codeText).join('\n');
  await cdp('Cheats', 'Add', { cheat: { name, format: engineFormat().engine, code, enabled: true } });
}

/** Writes codes once; says how many only the engine can apply. */
export async function sendOnce(codes: Code[]): Promise<{ bytes: number; engineOnly: number }> {
  let space = description()?.cpus.find(c => c.id === 'ee')?.code_space ?? 'ee';
  let raw = codes;
  let mask = 0x01ff_ffff;
  if (!usesCds()) {
    // Codes in the engine's format, written as raw codes (0/1/2: 8/16/32 bits) on the first CPU's bus.
    const d = description();
    const { studio } = engineFormat();
    const rawFormat = cheatFormats(d?.system.id ?? '').find(f => f.raw);
    space = d?.cpus[0]?.code_space ?? '';
    mask = 0x0fff_ffff;
    try {
      raw = !studio || !rawFormat || studio === rawFormat ? codes
        : convertCheats(codes.map(codeText).join('\n'), studio, rawFormat).split(/\r?\n/)
          .map(l => CODE_LINE.exec(l)).filter(m => !!m).map(m => parseCodeText({ code: m[1], value: m[2] }));
    } catch {
      return { bytes: 0, engineOnly: codes.length };
    }
  }
  const { writes, engineOnly } = onceWrites(raw, mask);
  let bytes = 0;
  for (const w of writes) {
    await cdp('Memory', 'Write', { address: { space, address: w.address }, data: toBase64(w.bytes) });
    bytes += w.bytes.length;
  }
  return { bytes, engineOnly };
}

/** Whether the engine holds a list's codes now. */
export async function engineHolds(list: CheatList): Promise<boolean> {
  const reply = await cdp<{ cheats?: Array<{ id: string; enabled: boolean }> }>('Cheats', 'List');
  return !!reply.cheats?.some(c => c.id === engineName(list) && c.enabled);
}
