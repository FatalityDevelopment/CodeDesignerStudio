import { describe, expect, it } from 'vitest';
import { valueHex } from './cdp';
import { controlFor, DEFAULT_KEYS } from './gameView';
import type { InputPort } from './cdp';
import { addressDigits, asciiOf, changedRegisters, parseAddress, typeNibble } from './debugModel';
import { registerBytes } from './debugViews';
import { regionAt } from './memoryEditor';
import { fromBase64 } from './cdp';
import type { Region } from './cdp';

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


describe('debugger helpers', () => {
  it('read typed addresses as hex, or decimal after #', () => {
    expect(parseAddress('0x00100000')).toBe(0x100000);
    expect(parseAddress('1fc0_0000')).toBe(0x1fc00000);
    expect(parseAddress('#4096')).toBe(4096);
    expect(parseAddress('nope')).toBeNull();
    expect(parseAddress('')).toBeNull();
  });

  it('type a byte a nibble at a time and show printable text', () => {
    expect(typeNibble(0x00, 0xa, true)).toBe(0xa0);
    expect(typeNibble(0xa0, 0x5, false)).toBe(0xa5);
    expect(asciiOf(0x41)).toBe('A');
    expect(asciiOf(0x0a)).toBe('.');
    expect(addressDigits(0x2000000)).toBe(7);
    expect(addressDigits(2 ** 32)).toBe(8);
  });

  it('encode typed register values little-endian at the register width', () => {
    expect([...fromBase64(registerBytes('0x1234', 32)!)]).toEqual([0x34, 0x12, 0, 0]);
    expect(fromBase64(registerBytes('1', 128)!).length).toBe(16);
    expect(registerBytes('123456789', 32)).toBeNull();
    expect(registerBytes('zz', 32)).toBeNull();
  });

  it('see which registers changed since the last pause', () => {
    expect([...changedRegisters({ a: { bytes: 'AQ==' }, b: { bytes: 'Ag==' } }, { a: { bytes: 'AQ==' }, b: { bytes: 'Aw==' } })]).toEqual(['b']);
  });

  it('find the innermost region holding an address', () => {
    const region = (id: string, start: number, length: number, children: Region[] = []): Region =>
      ({ id, name: id, start, length, kind: 'REGION_KIND_RAM', description: '', view: '', children, io_registers: [] });
    const map = [region('ram', 0, 0x1000, [region('stack', 0xf00, 0x100)]), region('io', 0x2000, 0x100)];
    expect(regionAt(map, 0x10)?.id).toBe('ram');
    expect(regionAt(map, 0xf80)?.id).toBe('stack');
    expect(regionAt(map, 0x2050)?.id).toBe('io');
    expect(regionAt(map, 0x1800)).toBeUndefined();
  });
});
