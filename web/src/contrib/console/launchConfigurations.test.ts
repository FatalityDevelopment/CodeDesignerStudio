import { describe, expect, it } from 'vitest';
import { registerLaunchConfigurations } from '../../platform/consoles';
import { launchConfigurations, launchProgram } from './consoleService';

describe('launch configurations', () => {
  it('list every pack\'s, and only one console\'s when asked', () => {
    const off = registerLaunchConfigurations([
      { name: 'NdsEmulator: game cartridge', program: '${emulator:ndsemulator}', args: ['run'], console: 'nds' },
      { name: 'Ps2Emulator: BIOS only', program: '${config:ps2Emulator.path}', args: ['bios'], console: 'ps2' },
    ]);
    try {
      expect(launchConfigurations().map(c => c.console)).toEqual(['nds', 'ps2']);
      expect(launchConfigurations('ps2').map(c => c.name)).toEqual(['Ps2Emulator: BIOS only']);
      expect(launchConfigurations('nds').map(c => c.name)).toEqual(['NdsEmulator: game cartridge']);
    } finally { off.dispose(); }
  });

  it('show an emulator that is not set up as an empty program', () => {
    expect(launchProgram({ name: 'x', program: '${emulator:not-set-up}', args: [] })).toBe('');
  });
});
