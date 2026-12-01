// Memory Diff's model: what changed between two sides (an emulator snapshot, memory now, or a dump file), as spans of
// changed bytes grouped into hunks the way a code diff groups changed lines, and the changed words as cheat codes.
//
// Snapshot sides are compared in the emulator (Snapshots.Diff), which never sends the memory itself; a dump file is
// compared here, against memory read now or another dump.

import { fromBase64 } from './cdp';

/** One side of a comparison. */
export type DiffSide =
  | { kind: 'snapshot'; id: string; name: string }
  | { kind: 'now' }
  | { kind: 'file'; path: string };

/** Bytes that differ: what they were on side A (`before`) and side B (`after`). */
export interface Change {
  space: string;
  address: number;
  before: Uint8Array;
  after: Uint8Array;
}

/** Changes close together, shown as one block. */
export interface Hunk {
  space: string;
  start: number;
  /** One past the last changed byte. */
  end: number;
  changes: Change[];
  /** Bytes that differ in it. */
  bytes: number;
}

/** A Snapshots.Diff reply's change, as the server sends it. */
export interface WireChange { range: { space: string; address: number | string; length: number | string }; before: string; after: string }

export function fromWire(c: WireChange): Change {
  return { space: c.range.space, address: Number(c.range.address), before: fromBase64(c.before), after: fromBase64(c.after) };
}

/**
 * The changes between two buffers of the same space starting at `base`, compared `granularity` bytes at a time
 * (a word that changed is one change, its unchanged bytes included); consecutive changed words join. Stops after
 * `limit` changes and says so.
 */
export function diffBuffers(a: Uint8Array, b: Uint8Array, space: string, base = 0, granularity = 4, limit = 100_000): { changes: Change[]; truncated: boolean } {
  const len = Math.min(a.length, b.length);
  const changes: Change[] = [];
  let start = -1;
  const close = (end: number) => {
    if (start < 0) { return; }
    changes.push({ space, address: base + start, before: a.slice(start, end), after: b.slice(start, end) });
    start = -1;
  };
  for (let at = 0; at < len; at += granularity) {
    const end = Math.min(len, at + granularity);
    let same = true;
    for (let i = at; i < end; i++) { if (a[i] !== b[i]) { same = false; break; } }
    if (same) { close(at); continue; }
    if (start < 0) {
      if (changes.length >= limit) { return { changes, truncated: true }; }
      start = at;
    }
  }
  close(len);
  return { changes, truncated: false };
}

/** Groups changes (sorted by address) into hunks; changes less than `gap` bytes apart share one. */
export function toHunks(changes: Change[], gap = 64): Hunk[] {
  const sorted = [...changes].sort((x, y) => x.space.localeCompare(y.space) || x.address - y.address);
  const out: Hunk[] = [];
  for (const c of sorted) {
    const end = c.address + c.after.length;
    let diff = 0;
    for (let i = 0; i < c.after.length; i++) { if (c.before[i] !== c.after[i]) { diff++; } }
    const last = out[out.length - 1];
    if (last && last.space === c.space && c.address - last.end < gap) {
      last.changes.push(c);
      last.end = Math.max(last.end, end);
      last.bytes += diff;
    } else {
      out.push({ space: c.space, start: c.address, end, changes: [c], bytes: diff });
    }
  }
  return out;
}

/** One aligned word of a hunk: its bytes on each side (undefined where a side's byte is not known: unchanged). */
export interface DiffWord {
  address: number;
  before: Array<number | undefined>;
  after: Array<number | undefined>;
  changed: boolean[];
}

/** A hunk's changed words, `size` bytes each, aligned. */
export function hunkWords(h: Hunk, size = 4): DiffWord[] {
  const words = new Map<number, DiffWord>();
  for (const c of h.changes) {
    for (let i = 0; i < c.after.length; i++) {
      const at = c.address + i;
      const word = at - (at % size);
      let w = words.get(word);
      if (!w) {
        w = { address: word, before: Array(size).fill(undefined), after: Array(size).fill(undefined), changed: Array(size).fill(false) };
        words.set(word, w);
      }
      w.before[at - word] = c.before[i];
      w.after[at - word] = c.after[i];
      w.changed[at - word] = c.before[i] !== c.after[i];
    }
  }
  return [...words.values()].filter(w => w.changed.some(Boolean)).sort((x, y) => x.address - y.address);
}

/** A word's little-endian value on one side, when all its bytes are known. */
export function wordValue(bytes: Array<number | undefined>): number | undefined {
  if (bytes.some(b => b === undefined)) { return undefined; }
  return bytes.reduceRight<number>((v, b) => v * 256 + (b as number), 0);
}

/** Total bytes that differ. */
export function changedBytes(hunks: Hunk[]): number {
  return hunks.reduce((n, h) => n + h.bytes, 0);
}
