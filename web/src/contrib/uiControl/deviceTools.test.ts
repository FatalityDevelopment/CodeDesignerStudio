import { describe, expect, it } from 'vitest';
import type { TargetDescription } from '../console/cdp';
import { formatDevices, formatListing, sizeText } from './deviceTools';
import { toolCaption } from './aiPointer';

const ps2 = {
  system: { id: 'ps2', name: 'PlayStation 2', manufacturer: 'Sony', variant: '' },
  game: { title: 'SOCOM II', serial: 'SCUS-97275', sha1: '', path: 'F:/Games/socom2.iso', region: 'NTSC-U' },
  storage: [
    { id: 'memcard-1', name: 'Memory Card (Slot 1)', kind: 'STORAGE_KIND_MEMORY_CARD', hot_swap: true, provided_by: '',
      formats: [{ id: 'ps2-memcard-8mb', name: '8 MB card', sizes: [8650752], extensions: ['.ps2'] }, { id: 'folder', name: 'Folder', sizes: [], extensions: [] }],
      current: { path: 'C:/cards/mem2', format: 'folder', size: 8650752, read_only: false } },
    { id: 'hdd', name: 'Hard Disk', kind: 'STORAGE_KIND_HARD_DISK', hot_swap: false, provided_by: 'dev9', current: null,
      formats: [{ id: 'ps2-hdd-raw', name: 'Raw image', sizes: [40 * 2 ** 30, 8 * 2 ** 30], extensions: ['.raw'] }] },
  ],
  expansions: [{ id: 'expansion-bay', name: 'Expansion Bay', location: 'back', current: 'network-adapter',
    options: [{ id: 'none', name: 'Nothing', description: '', requires_reset: true, adds_storage: [], adds_spaces: [], adds_settings: [] },
      { id: 'network-adapter', name: 'Network Adapter', description: '', requires_reset: true, adds_storage: ['hdd'], adds_spaces: [], adds_settings: [] }] }],
  input_ports: [{ id: 'port-1', name: 'Controller 1', devices: [], current_device: '', accessory_slots: [] }],
} as unknown as TargetDescription;

describe('the AI\'s device tools', () => {
  it('say what is connected: the game, each slot and what is in it, the accessories', () => {
    const text = formatDevices(ps2, 'connected');
    expect(text).toContain('game: SOCOM II [SCUS-97275] — F:/Games/socom2.iso');
    expect(text).toContain('memcard-1 — Memory Card (Slot 1) (memory card, swaps while playing): C:/cards/mem2 · folder · 8.3 MB');
    expect(text).toContain('folder (a folder)');
    expect(text).toContain('hdd — Hard Disk (hard disk, swap while stopped): empty');
    expect(text).toContain('sizes 40 GB/8 GB');
    expect(text).toContain('network-adapter [fitted] (needs a reset) adds hdd');
    expect(text).toContain('controller ports: Controller 1');
  });

  it('list what is on a medium', () => {
    const text = formatListing({ title: 'mem2', entries: [{ name: 'BASCUS-97275SOCOMII', kind: 'save', size: 75776, modified: new Date(Date.UTC(2026, 11, 2, 10, 5)), detail: 'SOCOM II' }], notes: ['folder card'] }, 'PS2 memory card');
    expect(text.split('\n')).toEqual(['mem2 (PS2 memory card) — folder card', '  BASCUS-97275SOCOMII  — save, 74 KB, 2026-12-02 10:05, SOCOM II']);
    expect(formatListing({ title: 'x', entries: [] }, 'b')).toContain('(empty)');
    expect([sizeText(512), sizeText(1536), sizeText(3 * 2 ** 20)]).toEqual(['512 bytes', '1.5 KB', '3 MB']);
  });

  it('caption every tool call for the user', () => {
    expect(toolCaption('mcp__ps2emulator__ps2_press', { buttons: ['cross', 'up'] })).toBe('Controller: pressing cross, up');
    expect(toolCaption('device_storage', { action: 'eject', slot: 'memcard-2' })).toBe('Eject memcard-2');
    expect(toolCaption('mcp__studio__media_list', { path: 'C:/cards/mem2', inner: 'BASCUS' })).toBe('Looking in C:/cards/mem2/BASCUS');
    expect(toolCaption('mcp__other__some_tool', {})).toBe('Some tool');
  });
});
