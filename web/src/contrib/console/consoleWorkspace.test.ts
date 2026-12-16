import { describe, expect, it } from 'vitest';
import ps2Pack from '../../../../packs/ps2/console.json';
import n64Pack from '../../../../packs/n64/console.json';
import { consoleFromManifest, type PackManifest } from '../packs/manifest';
import {
  fromWorkspacePath, newWorkspace, parseWorkspace, serializeWorkspace, toWorkspacePath, validateWorkspace,
  workspaceConsole, workspaceExtension, workspaceLaunch,
} from './consoleWorkspace';

const FILE = 'C:\\games\\socom\\SOCOM II.cdps2';
const ps2 = consoleFromManifest(ps2Pack as unknown as PackManifest);
const n64 = consoleFromManifest(n64Pack as unknown as PackManifest);

describe('console workspaces', () => {
  it('have one extension per console', () => {
    expect(workspaceExtension('ps2')).toBe('.cdps2');
    expect(workspaceConsole('C:\\games\\Mario.cdn64')).toBe('n64');
    expect(workspaceConsole('C:\\games\\notes.md')).toBeUndefined();
    expect(workspaceConsole('C:\\games\\card1.ps2')).toBeUndefined();
    expect(workspaceConsole('C:\\games\\cheatengine.cds')).toBeUndefined();
    expect(workspaceConsole('C:\\games\\CHEATS.CDS')).toBeUndefined();
  });

  it('keep paths inside their folder relative, and others absolute', () => {
    expect(toWorkspacePath(FILE, 'C:\\games\\socom\\cards\\slot1.ps2')).toBe('cards/slot1.ps2');
    expect(toWorkspacePath(FILE, 'F:\\Games\\SOCOM II.iso')).toBe('F:\\Games\\SOCOM II.iso');
    expect(fromWorkspacePath(FILE, 'cards/slot1.ps2')).toBe('C:\\games\\socom\\cards\\slot1.ps2');
    expect(fromWorkspacePath(FILE, 'F:\\Games\\game.iso')).toBe('F:\\Games\\game.iso');
    expect(fromWorkspacePath(FILE, '${config:ps2Emulator.path}')).toBe('${config:ps2Emulator.path}');
  });

  it('start with the game and firmware filled in, the rest left to launch', () => {
    const w = newWorkspace(ps2, 'SOCOM II');
    w.game = 'F:\\Games\\SOCOM II.iso';
    w.firmware = { bios: 'bios/scph70012.bin', nvram: 'bios/scph70012.nvm' };
    const launch = workspaceLaunch(FILE, w);
    expect(launch.program).toBe('${emulator:ps2emulator}');
    expect(launch.args).toEqual([
      'bios', 'C:\\games\\socom\\bios\\scph70012.bin', '--nvram', 'C:\\games\\socom\\bios\\scph70012.nvm',
      // The memory card, network adapter and hard disk settings, filled in by launch().
      '--memcard', '${config:ps2Emulator.memoryCard1}', '--memcard2', '${config:ps2Emulator.memoryCard2}',
      '${configFlag:ps2Emulator.network:--network}',
      '${onlineServer:ps2.ps2online:--online-server:ps2Emulator.online}', '${configFlag:ps2Emulator.online:--online}',
      '--online-settings', '${settingsFile:ps2Online:ps2Emulator.online}', '--hdd', '${config:ps2Emulator.hdd}',
      '${configFlag:ps2Emulator.fastBoot:--fast-boot}', '--disc', 'F:\\Games\\SOCOM II.iso',
      // The GS renderer (auto, gpu or cpu) and the GPU (dropped with its flag while empty: automatic).
      '--renderer', '${config:ps2Emulator.renderer}', '--gpu', '${config:ps2Emulator.gpu}', '--debug-server', '0', '--port-file', '${portFile}',
    ]);
    expect(launch.cwd).toBe('C:\\games\\socom');
    // No NVRAM: the argument is left empty, and launch() drops it with its flag.
    delete w.firmware.nvram;
    expect(workspaceLaunch(FILE, w).args.slice(2, 4)).toEqual(['--nvram', '']);
    // Unless the console keeps it in a setting: then the setting fills it, as launch() resolves it.
    expect(workspaceLaunch(FILE, w, ps2).args.slice(2, 4)).toEqual(['--nvram', '${config:ps2Emulator.nvram}']);
  });

  it('read back what they write, and say what is wrong with a broken file', () => {
    const w = newWorkspace(n64, 'Mario');
    expect(parseWorkspace(serializeWorkspace(w)).workspace).toEqual(w);
    expect(w.emulator).toMatchObject({ id: 'px86', program: '${emulator:px86}' });
    expect(w.emulator.args).toContain('-cdp-port-file');
    expect(parseWorkspace('{ nope').problems[0]).toMatch(/Not valid JSON/);
    expect(validateWorkspace({ console: 'ps2' })).toEqual(['"emulator" says how to start it: {"program", "args"}.']);
    expect(validateWorkspace({ console: 'ps2', emulator: { program: 'x', args: [1] } })).toEqual(['"emulator.args" is a list of strings.']);
  });
});
