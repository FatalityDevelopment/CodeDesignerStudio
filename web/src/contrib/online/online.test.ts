import { describe, expect, it } from 'vitest';
import { registerConfiguration, userSettings } from '../../platform/configuration';
import { resolveConfig, sectionSettingsJson } from '../console/consoleService';
import { formatLine } from './online';
import { formatAgo, formatBytes } from './serverStatus';

registerConfiguration({
  id: 'testOnline', title: 'Test', order: 99, properties: {
    'testEmu.online': { type: 'boolean', default: false, description: '' },
    'testOnline.universeName': { type: 'string', default: '', description: '' },
    'testOnline.dnasRegion': { type: 'string', default: 'us-gw', description: '' },
    'testOnline.autoCreateAccounts': { type: 'boolean', default: true, description: '' },
    'testOnline.announcements': { type: 'array', default: [], description: '' },
    'testOnline.universePatchVersion': { type: 'string', default: 'r0004', description: '' },
  },
});

const config = {
  name: 'Ps2Emulator', program: 'ps2.exe',
  args: ['bios', 'b.bin', '${configFlag:testEmu.online:--online}', '--online-settings', '${settingsFile:testOnline:testEmu.online}', '--hdd', ''],
};

describe('the online servers\' settings', () => {
  it('become a file of the section, without empty values', () => {
    userSettings.set({ 'testOnline.universeName': 'My Server', 'testOnline.autoCreateAccounts': false });
    expect(JSON.parse(sectionSettingsJson('testOnline'))).toEqual({ universeName: 'My Server', dnasRegion: 'us-gw', autoCreateAccounts: false, universePatchVersion: 'r0004' });
  });

  it('keep a value emptied on purpose when its default is not empty ("Empty: no patch check")', () => {
    userSettings.set({ 'testOnline.universePatchVersion': '' });
    expect(JSON.parse(sectionSettingsJson('testOnline')).universePatchVersion).toBe('');
  });

  it('go to the emulator only while Online is on', async () => {
    userSettings.set({ 'testEmu.online': false });
    const off = await resolveConfig(config);
    expect(off?.args).toEqual(['bios', 'b.bin']);
    expect(off?.files).toBeUndefined();

    userSettings.set({ 'testEmu.online': true, 'testOnline.universeName': 'My Server' });
    const on = await resolveConfig(config);
    expect(on?.args).toEqual(['bios', 'b.bin', '--online', '--online-settings', '${file:testOnline}']);
    expect(JSON.parse(on!.files!.testOnline).universeName).toBe('My Server');
  });
});

describe('the online servers\' log and status', () => {
  it('format as the output channel and the status screen show them', () => {
    const line = formatLine({ time_ms: new Date(2026, 11, 2, 10, 15, 3, 120).getTime(), level: 'info', server: 'MAS', text: '"Seal" logged in' });
    expect(line).toBe('2026-12-02 10:15:03.120 [info] [MAS] "Seal" logged in');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(3 * 1024 * 1024)).toBe('3.0 MB');
    expect(formatAgo(0)).toBe('never');
    expect(formatAgo(100_000, 130_000)).toBe('30 s ago');
    expect(formatAgo(0 + 1, 1 + 7_200_000)).toBe('2 h ago');
  });
});
