import { describe, expect, it } from 'vitest';
import { emulatorMcpServers, registerConsole, type ConsoleInfo } from './consoles';
import { registerConfiguration } from './configuration';

/** Sets the emulator's path as a setting's default (tests have no settings file). */
function setPath(path: string | undefined) {
  return registerConfiguration({ id: 'test', title: 'Test', order: 0, properties: { 'test.ndsPath': { type: 'string', default: path ?? '', description: 'The test emulator.' } } });
}

const ds: ConsoleInfo = {
  id: 'test-ds', name: 'Test DS', games: ['nds'], firmware: [], controllers: [], packId: 'test',
  emulators: [
    {
      id: 'testnds', name: 'TestNds', pathSetting: 'test.ndsPath', args: [],
      mcp: { args: ['mcp', '--attach', '${debugServer}'], debugServer: '127.0.0.1:28200', hello: 'TestNds', description: 'Tools.' },
    },
    { id: 'other', name: 'Other', pathSetting: 'test.otherPath', args: [] },
  ],
} as unknown as ConsoleInfo;

describe('emulator MCP servers', () => {
  registerConsole(ds);

  it('come from the packs, once the emulator is set up', () => {
    expect(emulatorMcpServers(null).find(s => s.name === 'testnds')).toBeUndefined();
    const path = setPath('C:\nds.exe');
    expect(emulatorMcpServers(null).find(s => s.name === 'testnds')).toEqual({
      name: 'testnds', command: 'C:\nds.exe', args: ['mcp', '--attach', '127.0.0.1:28200'], description: 'Tools.',
    });
    // An emulator without an MCP server gives none.
    expect(emulatorMcpServers(null).find(s => s.name === 'other')).toBeUndefined();
    path.dispose();
  });

  it('attach to the running emulator when Studio is connected to it', () => {
    const path = setPath('C:\nds.exe');
    const server = (connected: { address?: string; emulator?: string }) =>
      emulatorMcpServers(connected).find(s => s.name === 'testnds')!.args[2];
    expect(server({ address: '127.0.0.1:51234', emulator: 'TestNds' })).toBe('127.0.0.1:51234');
    expect(server({ address: '127.0.0.1:51234', emulator: 'Ps2Emulator' })).toBe('127.0.0.1:28200');
    path.dispose();
  });
});
