// The emulator's symbols (CDP Symbols: the game's ELF, the OS's syscall handlers and stubs, names other debuggers
// pushed) as labels: the ELF's in the game layer, the OS's (sources "os:...") in the OS layer, the rest in the user
// layer. Read again when a target connects, pauses or its modules change: a game's code, and its syscall stubs, load
// well after the emulator starts.

import { effect, untracked } from '../../base/signals';
import { cdp, hasCapability, modules, pauseCount, status } from './consoleService';
import { createLabelSet, type Label, type LabelLayer, type LabelSetHandle } from './labels';

export interface CdpSymbol {
  name: string;
  address?: { space: string; address: number } | null;
  size: number;
  kind: string;
  source: string;
}

/** The layer a symbol source's names go in. */
export function layerOf(source: string): LabelLayer {
  if (source === 'elf' || source.startsWith('elf:')) { return 'game'; }
  if (source.startsWith('os:')) { return 'os'; }
  return 'user';
}

const KINDS: Record<string, Label['kind']> = { SYMBOL_KIND_FUNCTION: 'function', SYMBOL_KIND_DATA: 'data' };

/** Symbols as labels, by source. */
export function symbolLabels(symbols: CdpSymbol[]): Map<string, Label[]> {
  const bySource = new Map<string, Label[]>();
  for (const s of symbols) {
    if (!s.address) { continue; }
    const label: Label = {
      space: s.address.space, address: s.address.address, name: s.name, kind: KINDS[s.kind] ?? 'label',
      size: s.size || undefined, detail: s.source,
    };
    bySource.set(s.source, [...bySource.get(s.source) ?? [], label]);
  }
  return bySource;
}

const sets = new Map<string, LabelSetHandle>();
let timer: ReturnType<typeof setTimeout> | undefined;

/** Puts these symbols in label sets, one per source; sources no longer listed are dropped. */
export function showSymbols(symbols: CdpSymbol[]): void {
  const bySource = symbolLabels(symbols);
  for (const [source, set] of sets) {
    if (!bySource.has(source)) { set.dispose(); sets.delete(source); }
  }
  for (const [source, labels] of bySource) {
    let set = sets.get(source);
    if (!set) { set = createLabelSet(`symbols:${source}`, layerOf(source), source); sets.set(source, set); }
    set.update(labels);
  }
}

/** Reads the symbols again (once, soon, when several things change together). */
export function refreshSymbols(delay = 0): void {
  clearTimeout(timer);
  timer = setTimeout(async () => {
    if (status().state !== 'connected' || !hasCapability('symbols')) { showSymbols([]); return; }
    try { showSymbols((await cdp<{ symbols: CdpSymbol[] }>('Symbols', 'List', {})).symbols); }
    catch { /* the next change tries again */ }
  }, delay);
}

let following = false;

/** Keeps the symbol labels in line with the target. */
export function followSymbols(): void {
  if (following) { return; }
  following = true;
  effect(() => {
    status(); modules(); pauseCount();
    untracked(() => refreshSymbols(500));
  });
}
