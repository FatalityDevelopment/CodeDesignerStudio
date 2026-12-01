import { describe, expect, it } from 'vitest';
import { describeTool, editDiff, groupTools, permissionQuestion, restorePoints } from './toolDisplay';
import { composeMessage } from './chatService';

describe('tool cards', () => {
  it('summarise the common tools as VS Code chat does', () => {
    expect(describeTool('Bash', { command: 'npm test\nsecond line' })).toEqual({ icon: 'terminal', verb: 'Ran', target: 'npm test' });
    expect(describeTool('Edit', { file_path: 'C:\\proj\\src\\a.ts' })).toMatchObject({ verb: 'Edited', target: 'a.ts', path: 'C:\\proj\\src\\a.ts' });
    expect(describeTool('Grep', { pattern: 'TODO' })).toMatchObject({ verb: 'Searched for', target: 'TODO' });
    expect(describeTool('mcp__ps2emulator__ps2_read_memory', {})).toEqual({ icon: 'plug', verb: 'ps2emulator:', target: 'ps2_read_memory' });
    expect(describeTool('SomethingNew', {})).toEqual({ icon: 'tools', verb: 'SomethingNew' });
  });

  it('ask approvals as questions', () => {
    expect(permissionQuestion('Bash', { command: 'rm -rf dist' })).toBe('Allow Claude to run rm -rf dist?');
    expect(permissionQuestion('Write', { file_path: '/p/new.ts' })).toBe('Allow Claude to write new.ts?');
    expect(permissionQuestion('Unknown', {})).toBe('Allow Claude to use Unknown?');
  });

  it('show edits as removed and added lines', () => {
    expect(editDiff({ old_string: 'a\nb', new_string: 'c' })).toEqual([{ kind: '-', text: 'a' }, { kind: '-', text: 'b' }, { kind: '+', text: 'c' }]);
    expect(editDiff({ content: 'new file' })).toEqual([{ kind: '+', text: 'new file' }]);
    expect(editDiff({ edits: [{ old_string: 'x', new_string: 'y' }] })).toEqual([{ kind: '-', text: 'x' }, { kind: '+', text: 'y' }]);
    expect(editDiff({ command: 'ls' })).toBeNull();
  });
});

describe('tools picker', () => {
  it('groups built-in tools first, then each MCP server\'s', () => {
    expect(groupTools(['mcp__ps2__read', 'Bash', 'mcp__filmcraft__render', 'Edit', 'mcp__ps2__step'])).toEqual([
      { group: 'Built-in', tools: [{ name: 'Bash', label: 'Bash' }, { name: 'Edit', label: 'Edit' }] },
      { group: 'filmcraft', tools: [{ name: 'mcp__filmcraft__render', label: 'render' }] },
      { group: 'ps2', tools: [{ name: 'mcp__ps2__read', label: 'read' }, { name: 'mcp__ps2__step', label: 'step' }] },
    ]);
  });
});

describe('restore points', () => {
  it('are the messages whose turn left changed or kept files', () => {
    const points = restorePoints([
      { kind: 'user' },
      { kind: 'edits', userItemId: 'u1', files: [{ status: 'undone' }] },
      { kind: 'edits', userItemId: 'u2', files: [{ status: 'undone' }, { status: 'kept' }] },
      { kind: 'edits', userItemId: 'u3', files: [{ status: 'changed' }] },
    ]);
    expect([...points]).toEqual(['u2', 'u3']);
  });
});

describe('messages with context', () => {
  it('name attached files and quote selections in a fence (images go as images, not named)', () => {
    expect(composeMessage('hi', [])).toBe('hi');
    const text = composeMessage('Fix it', [
      { kind: 'file', path: '/p/a.ts', label: 'a.ts' },
      { kind: 'image', path: '/shots/1.png', label: 'Pasted image' },
      { kind: 'selection', path: '/p/b.ts', label: 'b.ts:2-3', lines: [2, 3], text: 'x\n```\ny', language: 'typescript' },
    ]);
    expect(text).toBe('Fix it\n\nAttached (read these): /p/a.ts\n\nSelected in /p/b.ts (lines 2-3):\n````typescript\nx\n```\ny\n````');
  });
});
