import { afterEach, describe, expect, it } from 'vitest';
import { commandLabel, executeCommand, registerCommand, resetCommandsForTests, searchCommands, type Command } from './commands';

const cmd = (id: string, title: string, category?: string, extra: Partial<Command> = {}): Command =>
  ({ id, title, category, run: () => id, ...extra });

afterEach(resetCommandsForTests);

describe('commands', () => {
  it('runs registered commands and refuses duplicates', async () => {
    registerCommand(cmd('a', 'A'));
    expect(await executeCommand('a')).toBe('a');
    expect(() => registerCommand(cmd('a', 'Again'))).toThrow();
    expect(await executeCommand('missing')).toBeUndefined();
  });

  it('does not run disabled commands', async () => {
    let ran = false;
    registerCommand(cmd('d', 'D', undefined, { enabled: () => false, run: () => { ran = true; } }));
    await executeCommand('d');
    expect(ran).toBe(false);
  });

  it('labels with the category', () => {
    expect(commandLabel(cmd('x', 'Toggle Panel', 'View'))).toBe('View: Toggle Panel');
  });

  it('searches every word, title prefixes first, and hides hidden commands', () => {
    const all = [
      cmd('1', 'Toggle Panel Visibility', 'View'),
      cmd('2', 'Toggle Maximized Panel', 'View'),
      cmd('3', 'Panel Focus', 'View'),
      cmd('4', 'Secret Panel', 'View', { hidden: true }),
    ];
    expect(searchCommands(all, 'panel').map(c => c.id)).toEqual(['3', '2', '1']);
    expect(searchCommands(all, 'tog vis').map(c => c.id)).toEqual(['1']);
    expect(searchCommands(all, '').map(c => c.id)).toEqual(['3', '2', '1']);
  });
});
