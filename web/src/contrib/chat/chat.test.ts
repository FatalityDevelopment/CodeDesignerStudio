import { describe, expect, it } from 'vitest';
import { describeTool, editDiff, permissionQuestion } from './toolDisplay';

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
