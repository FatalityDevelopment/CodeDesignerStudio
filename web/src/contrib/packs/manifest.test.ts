import { describe, expect, it } from 'vitest';
import ps2Pack from '../../../../packs/ps2/console.json';
import {
  activationEvents, configurationFromManifest, consoleFromManifest, globMatches, matchesActivation, type PackManifest,
} from './manifest';

const ps2 = ps2Pack as PackManifest;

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
    expect(events).toEqual(['onConsole:ps2', 'onWorkspace:ps2', 'onOpenFile:*.ps2', 'onStartup']);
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

  it('put their settings in a section of their own', () => {
    expect(configurationFromManifest(ps2, 30)).toBeUndefined();
    const node = configurationFromManifest({
      ...ps2, contributes: { configuration: { properties: { 'ps2.x': { type: 'boolean', default: false, description: 'x' } } } },
    }, 31);
    expect(node).toMatchObject({ id: 'pack.ps2', title: 'PlayStation 2', order: 31 });
  });
});
