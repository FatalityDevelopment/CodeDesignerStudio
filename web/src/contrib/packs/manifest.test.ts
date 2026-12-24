import { describe, expect, it } from 'vitest';
import ps2Pack from '../../../../packs/ps2/console.json';
import {
  activationEvents, configurationFromManifest, configurationSectionsFromManifest, consoleFromManifest, globMatches, matchesActivation, type PackManifest,
} from './manifest';

const ps2 = ps2Pack as unknown as PackManifest;

describe('console packs', () => {
  it('describe their console and its emulators', () => {
    const c = consoleFromManifest(ps2);
    expect(c).toMatchObject({ id: 'ps2', name: 'PlayStation 2', packId: 'ps2', games: ['iso', 'bin', 'cso'] });
    expect(c.emulators.map(e => e.id)).toEqual(['ps2emulator', 'px86']);
    expect(c.emulators[0].pathSetting).toBe('ps2Emulator.path');
    expect(c.firmware.find(f => f.name === 'bios')?.setting).toBe('ps2Emulator.bios');
    // The registry's copy is its own.
    c.emulators[0].args.push('--extra');
    expect(ps2.emulators![0].args).not.toContain('--extra');
  });

  it('wake on their console, their workspaces and the files they handle', () => {
    const events = activationEvents({ ...ps2, activationEvents: ['onOpenFile:*.ps2', 'onStartup'] });
    expect(events).toEqual(['onConsole:ps2', 'onWorkspace:ps2', 'onCheatFormats', 'onOpenFile:*.ps2', 'onStartup']);
    expect(matchesActivation(events, 'onConsole:ps2')).toBe(true);
    expect(matchesActivation(events, 'onConsole:n64')).toBe(false);
    expect(matchesActivation(events, 'onWorkspace:PS2')).toBe(true);
    expect(matchesActivation(events, 'onOpenFile:C:\\cards\\Card1.PS2')).toBe(true);
    expect(matchesActivation(events, 'onOpenFile:C:\\cards\\card1.ps2.bak')).toBe(false);
    expect(matchesActivation(events, 'onStartup')).toBe(true);
    expect(matchesActivation(undefined, 'onStartup')).toBe(false);
  });

  it('match file globs against the name only', () => {
    expect(globMatches('*.z64', '/roms/mario.z64')).toBe(true);
    expect(globMatches('mario?.z64', 'C:\\roms\\mario2.z64')).toBe(true);
    expect(globMatches('*.z64', 'C:\\roms.z64\\readme.txt')).toBe(false);
    expect(globMatches('a+b(1).[x]', 'a+b(1).[x]')).toBe(true);
  });

  it('put their settings in a section of their own, under Emulators', () => {
    const plain = configurationFromManifest(ps2, 30);
    expect(plain).toMatchObject({ id: 'pack.ps2', title: 'PlayStation 2', order: 30, parent: 'packs' });
    // PX86's path is an entry of console.emulatorPaths; Ps2Emulator's is ps2Emulator.path, one of the pack's own.
    expect(Object.keys(plain.properties)).toEqual(['console.emulatorPaths.px86', ...Object.keys(ps2.contributes!.configuration!.properties)]);
    expect(plain.properties['ps2Emulator.path']).toMatchObject({ type: 'string', common: true });
    // A pack's own sections are under its own.
    const online = { id: 'online', title: 'Online', properties: { 'x.port': { type: 'integer' as const, minimum: 1, default: 1, description: 'x' } } };
    const sections = configurationSectionsFromManifest({ ...ps2, contributes: { configuration: { properties: {}, sections: [online] } } });
    expect(sections.map(s => [s.id, s.title, s.parent])).toEqual([['pack.ps2.online', 'Online', 'pack.ps2']]);
    expect(sections[0].properties['x.port']).toMatchObject({ type: 'integer', minimum: 1 });
    expect(plain.properties['console.emulatorPaths.px86']).toMatchObject({ title: 'PX86 Path', path: 'file', storedIn: { setting: 'console.emulatorPaths', key: 'px86' } });
    const node = configurationFromManifest({
      ...ps2, contributes: { configuration: { properties: { 'ps2.x': { type: 'boolean', default: false, description: 'x' } } } },
    }, 31);
    expect(Object.keys(node.properties)).toEqual(['console.emulatorPaths.px86', 'ps2.x']);
  });

  it('draw the DualShock 2 with the control ids Ps2Emulator describes', () => {
    // Ps2Emulator's Describe (crates/debug-server/src/cdp/describe.rs).
    const buttons = ['l2', 'r2', 'l1', 'r1', 'triangle', 'circle', 'cross', 'square', 'select', 'l3', 'r3', 'start', 'up', 'right', 'down', 'left'];
    const axes = ['l-stick-x', 'l-stick-y', 'r-stick-x', 'r-stick-y'];
    const [art] = consoleFromManifest(ps2, file => `/api/packs/ps2/files/${file}`).controllers;
    expect(art.image).toBe('/api/packs/ps2/files/art/dualshock2.webp');
    expect(Object.keys(art.buttons).filter(id => !buttons.includes(id))).toEqual([]);
    expect(art.sticks!.flatMap(st => [st.x, st.y]).filter(id => !axes.includes(id))).toEqual([]);
    // Every button is on the picture, the stick presses on the sticks.
    expect(buttons.filter(id => !(id in art.buttons) && !art.sticks!.some(st => st.press === id))).toEqual([]);
    for (const [x, y] of Object.values(art.buttons)) { expect(x > 0 && x < 100 && y > 0 && y < 100).toBe(true); }
  });
});
