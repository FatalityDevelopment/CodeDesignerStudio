import { describe, expect, it } from 'vitest';
import { parseKeys } from './actions';
import { followTarget, spaceId } from './followAi';

describe('AI control of the workbench', () => {
  it('reads shortcuts as keys and modifiers', () => {
    expect(parseKeys('ctrl+shift+p')).toMatchObject({ key: 'P', code: 'KeyP', ctrlKey: true, shiftKey: true, altKey: false });
    expect(parseKeys('Enter')).toMatchObject({ key: 'Enter', code: 'Enter', ctrlKey: false });
    expect(parseKeys('f9')).toMatchObject({ key: 'F9', code: 'F9' });
    expect(parseKeys('esc')).toMatchObject({ key: 'Escape' });
    expect(parseKeys('ctrl+g')).toMatchObject({ key: 'g', code: 'KeyG', ctrlKey: true });
    expect(parseKeys('space')).toMatchObject({ key: ' ', code: 'Space' });
    expect(parseKeys('alt+ArrowLeft')).toMatchObject({ key: 'ArrowLeft', altKey: true });
  });

  it('follows the emulator tools that work at an address', () => {
    expect(followTarget('mcp__ps2emulator__ps2_disassemble', { address: '0x00100000' })).toEqual({ view: 'disassembly', space: 'ee', address: 0x100000 });
    expect(followTarget('mcp__ps2emulator__ps2_read_memory', { space: 'iop_ram', address: '1f00' })).toEqual({ view: 'memory', space: 'iop-ram', address: 0x1f00 });
    expect(followTarget('mcp__ps2emulator__ps2_read_values', { addresses: ['00200000', '00200004'] })).toMatchObject({ view: 'memory', address: 0x200000 });
    expect(followTarget('mcp__ps2emulator__ps2_status', {})).toBeUndefined();
    expect(followTarget('mcp__ps2emulator__ps2_read_memory', { address: 'main' })).toBeUndefined();
    expect(followTarget('Read', { file_path: 'x' })).toBeUndefined();
  });

  it('names the MCP server\'s spaces as CDP does', () => {
    expect(spaceId(undefined)).toBe('ee');
    expect(spaceId('ee_ram')).toBe('ee-ram');
    expect(spaceId('RAM')).toBe('ee-ram');
    expect(spaceId('spr')).toBe('scratchpad');
  });
});
