import { describe, expect, it } from 'vitest';
import { bytesText, parseBytes } from './addressEditor';

describe('address editor', () => {
  it('show and read a word in the CPU byte order, or bytes as they are', () => {
    const le = new Uint8Array([0x05, 0x00, 0x02, 0x24]);
    expect(bytesText(le, false)).toBe('24020005');
    expect(bytesText(le, true)).toBe('05000224');
    expect(bytesText(new Uint8Array([1, 2]), false)).toBe('01 02');
    expect(parseBytes('24020005', false)).toEqual(le);
    expect(parseBytes('0x24020005', false)).toEqual(le);
    expect(parseBytes('05 00 02 24', false)).toEqual(le);
    expect(parseBytes('5', false)).toEqual(new Uint8Array([5, 0, 0, 0]));
    expect(parseBytes('zz', false)).toBeNull();
    expect(parseBytes('', false)).toBeNull();
    expect(parseBytes('123456789', false)).toBeNull();
  });
});
