// Where each of a target's screens goes in the game view: one picture of them all, placed as Describe suggests
// (the DS's top screen above its bottom one). Frames arrive one screen at a time and are drawn into their place.

import type { Screen } from './cdp';

export interface PlacedScreen {
  /** The screen id; empty for a frame of all screens composed by the emulator. */
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  touch: boolean;
}

export interface ScreenLayout {
  width: number;
  height: number;
  screens: PlacedScreen[];
}

/** Placements that come first along their axis (above, left), after (below, right), and which axis they set. */
const FIRST = new Set(['SCREEN_PLACEMENT_ABOVE', 'SCREEN_PLACEMENT_LEFT']);
const LAST = new Set(['SCREEN_PLACEMENT_BELOW', 'SCREEN_PLACEMENT_RIGHT']);
const ACROSS = new Set(['SCREEN_PLACEMENT_LEFT', 'SCREEN_PLACEMENT_RIGHT']);

/**
 * Lays the screens out in one picture: stacked (or side by side when a placement says left or right), each centred
 * across the other axis, in their placement order. A target with no screens described gets none.
 */
export function layoutScreens(screens: readonly Screen[]): ScreenLayout {
  const rank = (s: Screen) => (FIRST.has(s.placement) ? 0 : LAST.has(s.placement) ? 2 : 1);
  const ordered = screens.map((s, i) => ({ s, i })).sort((a, b) => rank(a.s) - rank(b.s) || a.i - b.i).map(x => x.s);
  const across = ordered.some(s => ACROSS.has(s.placement));
  const width = across ? ordered.reduce((n, s) => n + s.width, 0) : Math.max(0, ...ordered.map(s => s.width));
  const height = across ? Math.max(0, ...ordered.map(s => s.height)) : ordered.reduce((n, s) => n + s.height, 0);
  let at = 0;
  const placed = ordered.map(s => {
    const p = across
      ? { id: s.id, x: at, y: Math.floor((height - s.height) / 2), width: s.width, height: s.height, touch: s.touch }
      : { id: s.id, x: Math.floor((width - s.width) / 2), y: at, width: s.width, height: s.height, touch: s.touch };
    at += across ? s.width : s.height;
    return p;
  });
  return { width, height, screens: placed };
}

/** The screen under a point of the picture, and the point in that screen's pixels. */
export function screenAt(layout: ScreenLayout, x: number, y: number): { screen: PlacedScreen; x: number; y: number } | null {
  const screen = layout.screens.find(s => x >= s.x && x < s.x + s.width && y >= s.y && y < s.y + s.height);
  return screen ? { screen, x: x - screen.x, y: y - screen.y } : null;
}
