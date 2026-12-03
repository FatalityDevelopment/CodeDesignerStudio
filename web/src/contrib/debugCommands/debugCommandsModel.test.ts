import { describe, expect, it } from 'vitest';
import {
  categoryTree, commandLine, groupCommands, highlightCommand, inCategory, matches, mergeCommands, parseCommands, serializeCommands,
  type Token,
} from './debugCommandsModel';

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

  it('make a tree of categories from the groups, " · " between levels', () => {
    const { commands } = parseCommands(FILE);
    const tree = categoryTree(commands);
    expect(tree.map(c => [c.path, c.count, c.children.map(x => [x.name, x.count])])).toEqual([
      ['SOCOM II', 2, [['Bots', 2]]], ['Server', 1, []],
    ]);
    expect(commands.filter(c => inCategory(c, 'SOCOM II')).length).toBe(2);
    expect(commands.filter(c => inCategory(c, 'SOCOM')).length).toBe(0); // whole parts only
    expect(commands.filter(c => inCategory(c, '')).length).toBe(3);
  });

  it('colour a command line in pieces that join back into it', () => {
    const kinds = (line: string) => highlightCommand(line).filter(t => t.kind !== 'space').map(t => `${t.kind}:${t.text}`);
    const lines = [
      'python SOCOM2/bots/socom_bots.py add 1 5',
      'python "My Scripts/bots.py" remove 0x1F name=BOT1 --fast',
      "$env:Online__DebugApiPort = '10090'; dotnet run --project CodeDesigner.Ps2.Multiplayer",
    ];
    for (const line of lines) { expect(highlightCommand(line).map((t: Token) => t.text).join('')).toBe(line); }
    expect(kinds(lines[0])).toEqual(['program:python', 'path:SOCOM2/bots/socom_bots.py', 'subcommand:add', 'number:1', 'number:5']);
    expect(kinds(lines[1])).toEqual([
      'program:python', 'path:"My Scripts/bots.py"', 'subcommand:remove', 'number:0x1F', 'param:name', 'operator:=', 'string:BOT1', 'flag:--fast',
    ]);
    expect(kinds(lines[2])).toEqual([
      'variable:$env:Online__DebugApiPort', 'operator:=', "string:'10090'", 'operator:;',
      'program:dotnet', 'subcommand:run', 'flag:--project', 'text:CodeDesigner.Ps2.Multiplayer',
    ]);
  });

  it('import: what is already there is skipped, a taken id gets a new one', () => {
    const { commands } = parseCommands(FILE);
    const changed = { ...commands[0], args: 'add 2' };
    const merged = mergeCommands(commands, [commands[1], changed]);
    expect([merged.added, merged.skipped]).toEqual([1, 1]);
    expect(merged.commands.map(c => c.id)).toEqual(['add-bots', 'server', 'remove-bots', 'add-bots-2']);
  });
});
