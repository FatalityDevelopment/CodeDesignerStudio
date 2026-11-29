import { describe, expect, it } from 'vitest';
import { valueHex } from './cdp';
import { controlFor, DEFAULT_KEYS } from './gameView';
import type { InputPort } from './cdp';

const port = (controls: string[]): InputPort => ({
  id: 'port-1', name: 'Port 1', current_device: 'pad', accessory_slots: [],
  devices: [{ id: 'pad', name: 'Pad', controls: controls.map(id => ({ id, name: id, kind: 'INPUT_CONTROL_KIND_BUTTON', min: 0, max: 1, pressure: false })) }],
});

describe('game view keys', () => {
  it('press the first control the pad has, so one map serves every console', () => {
    const dualshock = port(['cross', 'circle', 'up', 'start']);
    const snes = port(['a', 'b', 'x', 'y', 'up', 'start']);
    expect(controlFor('KeyX', dualshock, DEFAULT_KEYS)).toBe('cross');
    expect(controlFor('KeyX', snes, DEFAULT_KEYS)).toBe('a');
    expect(controlFor('ArrowUp', snes, DEFAULT_KEYS)).toBe('up');
    expect(controlFor('KeyQ', snes, DEFAULT_KEYS)).toBeUndefined();
    expect(controlFor('KeyP', dualshock, DEFAULT_KEYS)).toBeUndefined();
    expect(controlFor('KeyX', undefined, DEFAULT_KEYS)).toBeUndefined();
  });
});

describe('register values', () => {
  it('read as hex of their width, most significant first', () => {
    expect(valueHex({ bytes: btoa(String.fromCharCode(0x34, 0x12)) }, 16)).toBe('1234');
    expect(valueHex({ bytes: btoa(String.fromCharCode(0x78, 0x56, 0x34, 0x12)) }, 32)).toBe('12345678');
    expect(valueHex(undefined, 32)).toBe('');
  });
});
