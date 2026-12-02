import { describe, expect, it } from 'vitest';
import { commandLine, groupCommands, matches, parseCommands, serializeCommands } from './debugCommandsModel';

const FILE = `﻿{
  "version": 1,
  "commands": [
    { "id": "add-bots", "group": "SOCOM II · Bots", "name": "Add bots", "interpreter": "python", "script": "SOCOM2/bots/socom_bots.py", "args": "add 1 5" },
    { "id": "server", "group": "Server", "name": "Start server", "interpreter": "", "script": "", "args": "dotnet run", "cwd": ".." },
    { "group": "SOCOM II · Bots", "name": "Remove bots", "interpreter": "python", "script": "My Scripts/bots.py", "args": "remove 1 23", "readme": "SOCOM2/BOTS.md#removing" },
    { "group": "Broken" }
  ]
}`;

describe('debug commands', () => {
  it('read Code Designer\'s file: entries without a name skipped, missing ids made up', () => {
    const file = parseCommands(FILE);
    expect(file.commands.map(c => [c.id, c.group, c.name])).toEqual([
      ['add-bots', 'SOCOM II · Bots', 'Add bots'], ['server', 'Server', 'Start server'], ['remove-bots', 'SOCOM II · Bots', 'Remove bots'],
    ]);
    expect(file.commands[1]).not.toHaveProperty('interpreter');
  });

  it('build the line typed into the terminal', () => {
    const [add, server, remove] = parseCommands(FILE).commands;
    expect(commandLine(add)).toBe('python SOCOM2/bots/socom_bots.py add 1 5');
    expect(commandLine(server)).toBe('dotnet run');
    expect(commandLine(remove)).toBe('python "My Scripts/bots.py" remove 1 23');
  });

  it('group in first-seen order, and search every word', () => {
    const { commands } = parseCommands(FILE);
    expect(groupCommands(commands).map(g => [g.name, g.commands.length])).toEqual([['SOCOM II · Bots', 2], ['Server', 1]]);
    expect(commands.filter(c => matches(c, 'bots REMOVE')).map(c => c.name)).toEqual(['Remove bots']);
    expect(commands.filter(c => matches(c, 'dotnet')).map(c => c.name)).toEqual(['Start server']);
  });

  it('write it back as Code Designer does, empty fields left out', () => {
    const text = serializeCommands(parseCommands(FILE));
    expect(text.startsWith('{\n  "version": 1,\n  "commands": [\n')).toBe(true);
    expect(parseCommands(text)).toEqual(parseCommands(FILE));
    expect(text).not.toContain('"interpreter": ""');
  });
});
