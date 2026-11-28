import { describe, expect, it } from 'vitest';
import { decodeText, detectEncoding, encodeText, isBinary, type Encoding } from './encoding';

describe('encodings', () => {
  it('detects byte-order marks', () => {
    expect(detectEncoding(new Uint8Array([0xef, 0xbb, 0xbf, 0x41]))).toBe('utf8bom');
    expect(detectEncoding(new Uint8Array([0xff, 0xfe, 0x41, 0]))).toBe('utf16le');
    expect(detectEncoding(new Uint8Array([0xfe, 0xff, 0, 0x41]))).toBe('utf16be');
    expect(detectEncoding(new TextEncoder().encode('plain'))).toBe('utf8');
  });

  it('round-trips text in every encoding, marks included', () => {
    const text = 'Ünïcode — 日本\r\nline 2\n';
    for (const e of ['utf8', 'utf8bom', 'utf16le', 'utf16be'] as Encoding[]) {
      const bytes = encodeText(text, e);
      expect(detectEncoding(bytes)).toBe(e);
      expect(decodeText(bytes)).toBe(text);
    }
  });

  it('calls files with NUL bytes binary, but not UTF-16 text', () => {
    expect(isBinary(new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 0, 1]))).toBe(true);
    expect(isBinary(encodeText('hello', 'utf16le'))).toBe(false);
    expect(isBinary(new TextEncoder().encode('just text'))).toBe(false);
    const late = new Uint8Array(10_000).fill(0x41);
    late[9_000] = 0;
    expect(isBinary(late)).toBe(false);
  });
});
