// Names for addresses, in layers. Each label set belongs to one layer; where two sets name the same address, the
// higher layer wins (user over game over modules over SDK over OS over hardware), so a name you give always shows.
// Sets are kept apart by id, so a source replaces its own labels without touching anyone else's.

import { computed, signal } from '../../base/signals';
import { toDisposable, type Disposable } from '../../base/disposable';
import type { TargetDescription } from './cdp';

/** The layers, highest first. */
export const LAYERS = ['user', 'game', 'modules', 'sdk', 'os', 'hardware'] as const;
export type LabelLayer = typeof LAYERS[number];

export interface Label {
  /** The memory space it is in (a Describe space id: "ee", "iop-ram"…). */
  space: string;
  address: number;
  name: string;
  kind?: 'function' | 'data' | 'label';
  /** Bytes it covers, when known. */
  size?: number;
  /** A line on where it came from ("cdvdman export 6"). */
  detail?: string;
}

export interface ResolvedLabel extends Label { layer: LabelLayer; source: string }

interface LabelSet { id: string; layer: LabelLayer; source: string; labels: Label[] }

export interface LabelSetHandle extends Disposable {
  /** Replaces the set's labels. */
  update(labels: Label[]): void;
}

const sets = signal<LabelSet[]>([]);

/** Starts a label set; its labels show until it is disposed. A second set with the same id replaces the first. */
export function createLabelSet(id: string, layer: LabelLayer, source: string): LabelSetHandle {
  const set: LabelSet = { id, layer, source, labels: [] };
  sets.update(list => [...list.filter(s => s.id !== id), set]);
  const replace = (labels: Label[]) => sets.update(list => list.map(s => s.id === id && s.source === source ? { ...s, labels } : s));
  return {
    update: labels => replace(labels),
    ...toDisposable(() => sets.update(list => list.filter(s => !(s.id === id && s.source === source)))),
  };
}

interface SpaceIndex { at: Map<number, ResolvedLabel>; sorted: number[] }

/** Every space's winning label per address, and the addresses in order. */
const index = computed(() => {
  const spaces = new Map<string, SpaceIndex>();
  const rank = (layer: LabelLayer) => LAYERS.indexOf(layer);
  // Lowest layer first, so higher layers overwrite.
  for (const set of [...sets()].sort((a, b) => rank(b.layer) - rank(a.layer))) {
    for (const label of set.labels) {
      let space = spaces.get(label.space);
      if (!space) { space = { at: new Map(), sorted: [] }; spaces.set(label.space, space); }
      space.at.set(label.address, { ...label, layer: set.layer, source: set.source });
    }
  }
  for (const space of spaces.values()) { space.sorted = [...space.at.keys()].sort((a, b) => a - b); }
  return spaces;
});

/** The label at exactly this address. */
export function labelAt(space: string, address: number): ResolvedLabel | undefined {
  return index().get(space)?.at.get(address);
}

/**
 * The nearest label at or below an address, with the distance to it: "sceCdRead+0x14". Only within `limit` bytes
 * (or the label's size, when it has one).
 */
export function labelNear(space: string, address: number, limit = 0x1000): { label: ResolvedLabel; offset: number } | undefined {
  const s = index().get(space);
  if (!s) { return undefined; }
  let lo = 0;
  let hi = s.sorted.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (s.sorted[mid] <= address) { found = mid; lo = mid + 1; } else { hi = mid - 1; }
  }
  if (found < 0) { return undefined; }
  const label = s.at.get(s.sorted[found])!;
  const offset = address - label.address;
  return offset < (label.size ?? limit) ? { label, offset } : undefined;
}

/** "name" or "name+0x14". */
export function labelText(near: { label: Label; offset: number }): string {
  return near.offset ? `${near.label.name}+0x${near.offset.toString(16)}` : near.label.name;
}

/**
 * Where labels for a CPU's code addresses are kept: a memory space's addresses wrap at its size (IOP RAM's mirrors,
 * KSEG addresses), so a label at an offset names every alias of it.
 */
export function labelAddress(d: TargetDescription, spaceId: string, address: number): number {
  const space = d.spaces.find(s => s.id === spaceId);
  return space?.kind === 'SPACE_KIND_MEMORY' && space.size > 0 ? address % space.size : address;
}

/** How many labels each layer has (for status text). */
export function labelCount(): number {
  return sets().reduce((n, s) => n + s.labels.length, 0);
}
