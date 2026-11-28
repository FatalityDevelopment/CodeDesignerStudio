import { describe, expect, it } from 'vitest';
import { parsePairs, splitArgs } from './mcpEditor';

describe('the Add Server form', () => {
  it('splits arguments, keeping quoted parts together', () => {
    expect(splitArgs('mcp --root "C:\\My Folder" --flag')).toEqual(['mcp', '--root', 'C:\\My Folder', '--flag']);
    expect(splitArgs(`a 'b c' "d \\"e\\""`)).toEqual(['a', 'b c', 'd "e"']);
    expect(splitArgs('   ')).toEqual([]);
  });

  it('reads KEY=value and Header: value lines', () => {
    expect(parsePairs('API_KEY=abc=def\nnot a pair\n DEBUG = 1 ', '=')).toEqual({ API_KEY: 'abc=def', DEBUG: '1' });
    expect(parsePairs('Authorization: Bearer x:y', ':')).toEqual({ Authorization: 'Bearer x:y' });
  });
});
