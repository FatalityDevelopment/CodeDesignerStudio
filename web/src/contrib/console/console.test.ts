import { describe, expect, it } from 'vitest';
import { fromBase64, valueHex, type InputPort, type Region } from './cdp';
import { addressDigits, asciiOf, changedRegisters, codeAddressProblem, parseAddress, typeNibble } from './debugModel';
import { registerBytes } from './debugViews';
import { bindingsFor, controlValues, defaultBindings, gamepadInputName, keyName, rebind, unbind } from './inputMap';
import { regionAt } from './memoryEditor';

describe('controller bindings', () => {
  const pad = (controls: Array<[string, string, number?, number?]>): InputPort => ({
    id: 'port-1', name: 'Port 1', current_device: 'pad', accessory_slots: [],
    devices: [{ id: 'pad', name: 'Pad', controls: controls.map(([id, kind, min = 0, max = 1]) => ({ id, name: id, kind: `INPUT_CONTROL_KIND_${kind}`, min, max, pressure: false })) }],
  });
  const dualshock = pad([['cross', 'BUTTON'], ['start', 'BUTTON'], ['up', 'BUTTON'], ['l-stick-x', 'AXIS', 0, 255]]);
  const snes = pad([['a', 'BUTTON'], ['b', 'BUTTON'], ['start', 'BUTTON'], ['up', 'BUTTON']]);

  it('default to the ids each pad has, so one map serves every console', () => {
    expect(defaultBindings(dualshock.devices[0]).keyboard.KeyX).toBe('cross');
    expect(defaultBindings(snes.devices[0]).keyboard.KeyX).toBe('a');
    expect(defaultBindings(snes.devices[0]).keyboard.KeyQ).toBeUndefined();
    expect(defaultBindings(dualshock.devices[0]).gamepad.a0).toBe('l-stick-x');
    expect(bindingsFor('nothing-saved', dualshock).keyboard.Enter).toBe('start');
  });

  it('turn held keys and a gamepad into control values, axes in the control range', () => {
    const device = dualshock.devices[0];
    const bindings = defaultBindings(device);
    expect(controlValues(device, bindings, new Set(['KeyX']), null)).toEqual({ cross: 1, start: 0, up: 0, 'l-stick-x': 127 });
    const stick = controlValues(device, bindings, new Set(), { buttons: new Set([9]), axes: [-1, 0] });
    expect(stick.start).toBe(1);
    expect(stick['l-stick-x']).toBe(0);
  });

  it('rebind an input to one control at a time, and unbind', () => {
    const bindings = defaultBindings(dualshock.devices[0]);
    const moved = rebind(bindings, 'keyboard', 'KeyP', 'cross');
    expect(moved.keyboard.KeyP).toBe('cross');
    expect(moved.keyboard.KeyX).toBeUndefined();
    expect(Object.values(unbind(moved, 'cross').keyboard)).not.toContain('cross');
    expect(keyName('ArrowUp')).toBe('↑');
    expect(keyName('KeyX')).toBe('X');
    expect(gamepadInputName('a1-')).toBe('Axis 1 -');
    expect(gamepadInputName('b9')).toBe('Button 9');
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
  it('refuse to send a CPU where nothing is (a DS Go To past its buses hung the emulator)', () => {
    const arm9 = { name: 'ARM9', address_bits: 32 };
    const region = (start: number, length: number, children: Region[] = []): Region => ({ id: `r${start}`, name: 'r', start, length, kind: '', description: '', view: '', children, io_registers: [] });
    const bus = { name: 'ARM9 bus', base: 0, size: 2 ** 32, regions: [region(0x0200_0000, 0x40_0000), region(0xFFFF_0000, 0x8000)] };
    expect(codeAddressProblem(arm9, bus, 0x0200_1000)).toBeNull();
    expect(codeAddressProblem(arm9, bus, 0xFFFF_0004)).toBeNull();
    expect(codeAddressProblem(arm9, bus, 0x0900_0000)).toMatch(/Nothing is mapped at 0x9000000/);
    expect(codeAddressProblem(arm9, bus, 0x1_0000_0000)).toMatch(/past the ARM9's 32-bit addresses/);
    expect(codeAddressProblem(arm9, bus, Number.MAX_SAFE_INTEGER + 2)).toMatch(/not an address/);
    // A space that describes no regions (a memory dump) only checks its bounds.
    const dump = { name: 'Dump', base: 0, size: 0x200_0000, regions: [] };
    expect(codeAddressProblem({ name: 'EE', address_bits: 32 }, dump, 0x10_0000)).toBeNull();
    expect(codeAddressProblem({ name: 'EE', address_bits: 32 }, dump, 0x200_0000)).toMatch(/outside Dump/);
    expect(codeAddressProblem(arm9, undefined, 0x1234)).toBeNull();
  });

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
