import { describe, expect, it } from 'vitest';
import {
  consoleInfo, fromWorkspacePath, newWorkspace, parseWorkspace, serializeWorkspace, toWorkspacePath, validateWorkspace,
  workspaceConsole, workspaceExtension, workspaceLaunch,
} from './consoleWorkspace';

const FILE = 'C:\\games\\socom\\SOCOM II.cdps2';

describe('console workspaces', () => {
  it('have one extension per console', () => {
    expect(workspaceExtension('ps2')).toBe('.cdps2');
    expect(workspaceConsole('C:\\games\\Mario.cdn64')).toBe('n64');
    expect(workspaceConsole('C:\\games\\notes.md')).toBeUndefined();
    expect(workspaceConsole('C:\\games\\card1.ps2')).toBeUndefined();
  });

  it('keep paths inside their folder relative, and others absolute', () => {
    expect(toWorkspacePath(FILE, 'C:\\games\\socom\\cards\\slot1.ps2')).toBe('cards/slot1.ps2');
    expect(toWorkspacePath(FILE, 'F:\\Games\\SOCOM II.iso')).toBe('F:\\Games\\SOCOM II.iso');
    expect(fromWorkspacePath(FILE, 'cards/slot1.ps2')).toBe('C:\\games\\socom\\cards\\slot1.ps2');
    expect(fromWorkspacePath(FILE, 'F:\\Games\\game.iso')).toBe('F:\\Games\\game.iso');
    expect(fromWorkspacePath(FILE, '${config:ps2Emulator.path}')).toBe('${config:ps2Emulator.path}');
  });

  it('start with the game and firmware filled in, the rest left to launch', () => {
    const w = newWorkspace(consoleInfo('ps2')!, 'SOCOM II');
    w.game = 'F:\\Games\\SOCOM II.iso';
    w.firmware = { bios: 'bios/scph70012.bin', nvram: 'bios/scph70012.nvm' };
    const launch = workspaceLaunch(FILE, w);
    expect(launch.program).toBe('${config:ps2Emulator.path}');
    expect(launch.args).toEqual([
      'bios', 'C:\\games\\socom\\bios\\scph70012.bin', '--nvram', 'C:\\games\\socom\\bios\\scph70012.nvm',
      '--disc', 'F:\\Games\\SOCOM II.iso', '--debug-server', '0', '--port-file', '${portFile}',
    ]);
    expect(launch.cwd).toBe('C:\\games\\socom');
    // No NVRAM: the argument is left empty, and launch() drops it with its flag.
    delete w.firmware.nvram;
    expect(workspaceLaunch(FILE, w).args.slice(2, 4)).toEqual(['--nvram', '']);
  });

  it('read back what they write, and say what is wrong with a broken file', () => {
    const w = newWorkspace(consoleInfo('n64')!, 'Mario', 'C:\\emu\\PX86.exe');
    expect(parseWorkspace(serializeWorkspace(w)).workspace).toEqual(w);
    expect(w.emulator.args).toContain('-cdp-port-file');
    expect(parseWorkspace('{ nope').problems[0]).toMatch(/Not valid JSON/);
    expect(validateWorkspace({ console: 'ps2' })).toEqual(['"emulator" says how to start it: {"program", "args"}.']);
    expect(validateWorkspace({ console: 'ps2', emulator: { program: 'x', args: [1] } })).toEqual(['"emulator.args" is a list of strings.']);
  });
});
