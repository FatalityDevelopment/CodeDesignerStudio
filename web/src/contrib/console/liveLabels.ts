// Members where they are now. A label set's members (struct fields, fields behind pointers) have no fixed address: each
// is a path followed through the game's pointers (labelModel.ts). Here the paths are resolved against the running game
// whenever it pauses, when the sets change, and about once a second while it runs, and the members go to the label
// index at the addresses they resolve to, as "PlayerState.health". So the listing, hints, references and call stacks
// name live structures, as Code Designer's did.

import { computed, effect, signal, untracked } from '../../base/signals';
import { cdp, pauseCount, paused, status } from './consoleService';
import { fromBase64 } from './cdp';
import { createLabelSet, type Label, type LabelSetHandle } from './labels';
import { displayName, formatLive, liveLength, parsePath, resolvePaths, stringOf, typeOf, type LabelEntry, type ReadMany } from './labelModel';
import { LABEL_SPACE, eeSets } from './labelSets';

/** How often members are resolved again while the game runs. */
const RUNNING_REFRESH_MS = 1000;
/** Reads one ReadMany carries, at most. */
const READS_PER_CALL = 4096;

/** Reads `length` bytes at each address of `space`, through CDP Memory.ReadMany (peeking, so device registers are
 *  not disturbed). */
export const readManyIn = (space: string): ReadMany => async (addresses, length) => {
  const out: Array<Uint8Array | null> = [];
  for (let k = 0; k < addresses.length; k += READS_PER_CALL) {
    const chunk = addresses.slice(k, k + READS_PER_CALL);
    const reply = await cdp<{ results: Array<{ data: string; unreadable: Array<{ offset: number; length: number }> }> }>('Memory', 'ReadMany', {
      ranges: chunk.map(address => ({ space, address, length })), peek: true,
    });
    for (const r of reply.results) { out.push(r.unreadable.length ? null : fromBase64(r.data)); }
  }
  return out;
};

/** Reads in the EE's space, where labels are unless their set says otherwise. */
export const readMany: ReadMany = readManyIn(LABEL_SPACE);

/** Where each member path resolves now (null: its pointer is null or unreadable). */
export const resolved = signal<ReadonlyMap<string, number | null>>(new Map());

/** Live values of the labels that show one (dynamic labels and strings), by their address in the game now. */
export const liveValueAt = signal<ReadonlyMap<number, string>>(new Map());

/**
 * The live values of entries at the addresses they are at, as Code Designer reads them: strings up to their zero (or,
 * when the first byte is not text, the string the word there points at), the rest by type. Keyed by entry address.
 */
export async function readLiveValues(
  entries: ReadonlyArray<{ entry: LabelEntry; at: number }>, read: ReadMany = readMany,
): Promise<Map<string, string>> {
  const values = new Map<string, string>();
  const byLength = new Map<number, Array<{ entry: LabelEntry; at: number }>>();
  for (const e of entries) {
    const n = liveLength(e.entry);
    byLength.set(n, [...byLength.get(n) ?? [], e]);
  }
  const pointed: Array<{ entry: LabelEntry; at: number }> = [];
  for (const [length, list] of byLength) {
    const bytes = await read(list.map(e => e.at), length);
    list.forEach((e, k) => {
      const b = bytes[k];
      if (!b) { return; }
      const isString = typeOf(e.entry) === 'String' || e.entry.valueType?.toLowerCase() === 'string';
      const text = isString ? stringOf(b) : null;
      if (isString && text === null && b.length >= 4) {
        const target = (b[0] | (b[1] << 8) | (b[2] << 16) | (b[3] << 24)) >>> 0;
        if (target) { pointed.push({ entry: e.entry, at: target }); }
        return;
      }
      values.set(e.entry.address, isString ? `"${text}"` : formatLive(b, e.entry));
    });
  }
  if (pointed.length) {
    const bytes = await read(pointed.map(p => p.at), 64);
    pointed.forEach((p, k) => {
      const text = bytes[k] && stringOf(bytes[k]!);
      if (text !== null && text !== undefined) { values.set(p.entry.address, `"${text}"`); }
    });
  }
  return values;
}

/** Whether a label shows a live value beside its name in the listing. */
export function showsValue(e: LabelEntry): boolean {
  return !!e.dynamic || typeOf(e) === 'String';
}

/** The members of every set that are shown (hidden ones and those under hidden parents are left out). */
const members = computed(() => {
  const out: Array<{ set: string; entry: LabelEntry; parents: Map<string, LabelEntry> }> = [];
  for (const set of eeSets()) {
    const byAddress = new Map(set.entries.map(e => [e.address, e]));
    const hiddenAbove = (e: LabelEntry): boolean => {
      for (let p = e.parentAddress, depth = 0; p && depth < 16; depth++) {
        const parent = byAddress.get(p);
        if (!parent) { return false; }
        if (parent.hidden) { return true; }
        p = parent.parentAddress;
      }
      return false;
    };
    for (const e of set.entries) {
      if (e.parentAddress && !e.hidden && !hiddenAbove(e)) { out.push({ set: set.setName, entry: e, parents: byAddress }); }
    }
  }
  return out;
});

let handle: LabelSetHandle | null = null;
let running = false;

/** Roots that show a live value (members are found through `members`). */
const valueRoots = computed(() => eeSets().flatMap(s => s.entries.filter(e => !e.parentAddress && !e.hidden && showsValue(e))));

async function refresh(): Promise<void> {
  if (running) { return; }
  const list = members();
  const roots = valueRoots();
  if (status().state !== 'connected' || (!list.length && !roots.length)) {
    resolved.set(new Map()); liveValueAt.set(new Map()); handle?.update([]); return;
  }
  running = true;
  try {
    const where = await resolvePaths(list.map(m => m.entry.address), readMany);
    resolved.set(where);
    // Live values, at the address each label is at now.
    const shown = [
      ...roots.map(entry => ({ entry, at: parsePath(entry.address)?.root ?? -1 })),
      ...list.filter(m => showsValue(m.entry)).map(m => ({ entry: m.entry, at: where.get(m.entry.address) ?? -1 })),
    ].filter(e => e.at >= 0);
    const values = await readLiveValues(shown);
    liveValueAt.set(new Map(shown.flatMap(e => (values.has(e.entry.address) ? [[e.at, values.get(e.entry.address)!] as [number, string]] : []))));
    const labels: Label[] = [];
    for (const { set, entry, parents } of list) {
      const address = where.get(entry.address);
      if (address === null || address === undefined) { continue; }
      const type = typeOf(entry);
      labels.push({
        space: LABEL_SPACE, address, name: displayName(entry, parents), detail: entry.comment || `member, ${set}`,
        kind: type === 'Function' ? 'function' : 'data',
      });
    }
    handle?.update(labels);
  } catch {
    // Not readable now (the target went away); the next pause tries again.
  } finally {
    running = false;
  }
}

let following = false;

/** Keeps members at the addresses they resolve to. */
export function followLiveLabels(): void {
  if (following) { return; }
  following = true;
  handle = createLabelSet('live-members', 'user', 'label set members');
  effect(() => {
    members(); valueRoots(); pauseCount(); status();
    untracked(() => void refresh());
  });
  // While the game runs its structures move and its values change; follow them about once a second.
  setInterval(() => {
    if (status().state === 'connected' && !paused() && (members().length || valueRoots().length)) { void refresh(); }
  }, RUNNING_REFRESH_MS);
}
