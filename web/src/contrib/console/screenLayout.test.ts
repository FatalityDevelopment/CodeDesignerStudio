import { describe, expect, it } from 'vitest';
import type { Screen } from './cdp';
import { layoutScreens, screenAt } from './screenLayout';

const screen = (id: string, width: number, height: number, placement = 'SCREEN_PLACEMENT_UNSPECIFIED', touch = false): Screen =>
  ({ id, name: id, width, height, aspect_x: 4, aspect_y: 3, touch, layout_group: '', placement });

describe('screen layout', () => {
  it('stacks the DS screens, top above bottom, whatever order they are described in', () => {
    const layout = layoutScreens([
      screen('bottom', 256, 192, 'SCREEN_PLACEMENT_BELOW', true),
      screen('top', 256, 192, 'SCREEN_PLACEMENT_ABOVE'),
    ]);
    expect(layout).toMatchObject({ width: 256, height: 384 });
    expect(layout.screens.map(s => [s.id, s.y])).toEqual([['top', 0], ['bottom', 192]]);
  });

  it('puts screens side by side when placed left and right, centring the smaller one', () => {
    const layout = layoutScreens([screen('left', 320, 240, 'SCREEN_PLACEMENT_LEFT'), screen('right', 160, 120, 'SCREEN_PLACEMENT_RIGHT')]);
    expect(layout).toMatchObject({ width: 480, height: 240 });
    expect(layout.screens[1]).toMatchObject({ x: 320, y: 60 });
  });

  it('keeps one screen as it is, and finds the screen under a point', () => {
    expect(layoutScreens([screen('main', 640, 448)])).toMatchObject({ width: 640, height: 448 });
    const ds = layoutScreens([screen('top', 256, 192, 'SCREEN_PLACEMENT_ABOVE'), screen('bottom', 256, 192, 'SCREEN_PLACEMENT_BELOW', true)]);
    expect(screenAt(ds, 10, 200)).toMatchObject({ screen: { id: 'bottom', touch: true }, x: 10, y: 8 });
    expect(screenAt(ds, 300, 10)).toBeNull();
    expect(layoutScreens([])).toEqual({ width: 0, height: 0, screens: [] });
  });
});
