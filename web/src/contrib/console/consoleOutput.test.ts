import { describe, expect, it, vi } from 'vitest';

const shown: string[] = [];
vi.mock('../../platform/output', () => ({ appendToChannel: (_: string, line: string) => { shown.push(line); } }));

const { appendOutputLine } = await import('./consoleService');

describe('emulator output', () => {
  it('shows a line the process and the console events both give once, in the order it first came', () => {
    shown.length = 0;
    appendOutputLine('process', 'loadmodule: fname SIO2MAN.IRX');
    appendOutputLine('process', 'loadmodule: id 25, ret 0');
    appendOutputLine('console', 'loadmodule: fname SIO2MAN.IRX');
    appendOutputLine('console', 'loadmodule: id 25, ret 0');
    // A line only one source gives, and the same line given twice by both.
    appendOutputLine('process', 'GS renderer: GPU');
    appendOutputLine('console', 'inetctl: Waiting I/F Event');
    appendOutputLine('console', 'inetctl: Waiting I/F Event');
    appendOutputLine('process', 'inetctl: Waiting I/F Event');
    appendOutputLine('process', 'inetctl: Waiting I/F Event');
    expect(shown).toEqual([
      'loadmodule: fname SIO2MAN.IRX', 'loadmodule: id 25, ret 0', 'GS renderer: GPU',
      'inetctl: Waiting I/F Event', 'inetctl: Waiting I/F Event',
    ]);
  });
});
