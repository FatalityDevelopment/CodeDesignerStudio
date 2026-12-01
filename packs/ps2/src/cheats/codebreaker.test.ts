import { describe, expect, it } from 'vitest';
import beefEnc from './fixtures/beef.enc?raw';
import beefTxt from './fixtures/beef.txt?raw';
import games3Enc from './fixtures/games3.enc?raw';
import games3Txt from './fixtures/games3.txt?raw';
import gtlcpimpEnc from './fixtures/gtlcpimp.enc?raw';
import gtlcpimpTxt from './fixtures/gtlcpimp.txt?raw';
import { cb1Decrypt, cb1Encrypt, CodeBreaker, modInverse } from './codebreaker';
import { convertPs2Codes, detectPs2Format } from './omni/engine';

const decryptCodeList = (text: string) => convertPs2Codes(text, 'ps2.cb', 'ps2.cb-raw');
const encryptCodeList = (text: string, v: 'v1' | 'v7') => convertPs2Codes(text, 'ps2.cb-raw', v === 'v1' ? 'ps2.cb' : 'ps2.cb7');

const FIXTURES: Record<string, string> = {
  'beef.enc': beefEnc, 'beef.txt': beefTxt, 'games3.enc': games3Enc, 'games3.txt': games3Txt,
  'gtlcpimp.enc': gtlcpimpEnc, 'gtlcpimp.txt': gtlcpimpTxt,
};
const fixture = (name: string) => FIXTURES[name].replace(/\r\n/g, '\n').trimEnd();

/** One test block of beef.enc / beef.txt, by its title. */
function block(text: string, title: string): string {
  const start = text.indexOf(`"${title}"`);
  const end = text.indexOf('\n\n"', start);
  return text.slice(start, end < 0 ? undefined : end);
}

describe('CodeBreaker codes (cb2util\'s test lists, through the converter)', () => {
  it('decrypt cb2util\'s fixtures exactly as cb2util does', () => {
    for (const name of ['beef', 'gtlcpimp', 'games3']) {
      expect(decryptCodeList(fixture(`${name}.enc`)), name).toBe(fixture(`${name}.txt`));
    }
  });

  it('encrypt raw codes to the same v1 and v7 lists', () => {
    const enc = fixture('beef.enc');
    const raw = block(fixture('beef.txt'), 'Test 1: raw');
    expect(encryptCodeList(raw, 'v1').replace('Test 1: raw', 'Test 2: v1 encrypted')).toBe(block(enc, 'Test 2: v1 encrypted'));
    expect(encryptCodeList(raw, 'v7').replace('Test 1: raw', 'Test 3: v7 encrypted')).toBe(block(enc, 'Test 3: v7 encrypted'));
  });

  it('write the common v7 key as B4336FA9 4DFEFB79', () => {
    expect(cb1Encrypt(0xbeefc0de, 0)).toEqual([0xb4336fa9, 0x4dfefb79]);
    expect(cb1Decrypt(0xb4336fa9, 0x4dfefb79)).toEqual([0xbeefc0de, 0]);
  });

  it('round-trip every v1 command and values', () => {
    for (let cmd = 0; cmd < 16; cmd++) {
      const addr = ((cmd << 28) | 0x0123456) >>> 0;
      const [a, v] = cb1Encrypt(addr, 0xdeadbeef);
      expect(cb1Decrypt(a, v)).toEqual([addr, 0xdeadbeef]);
    }
  });

  it('round-trip v7 lists, including a re-key and BEEFC0DF', () => {
    const raw = ['"Game"', 'Codes', '2096F5B8 000000BE', 'BEEFC0DF 12345678', '00000000 00000000', '201F6024 00000000', '4011A050 00020001', '00000000 00000000'].join('\n');
    const encrypted = encryptCodeList(raw, 'v7');
    // The keying lines (the beefcodes, and the line after BEEFC0DF) are left out of the decrypted list.
    expect(decryptCodeList(encrypted)).toBe(['"Game"', 'Codes', '2096F5B8 000000BE', '201F6024 00000000', '4011A050 00020001', '00000000 00000000'].join('\n'));
  });

  it('invert odd numbers modulo 2^32', () => {
    for (const x of [1, 3, 0xbeefc0df, 0xffffffff, 0x12345679]) { expect(Math.imul(x, modInverse(x)) >>> 0).toBe(1); }
  });

  it('tell raw lists from encrypted ones', () => {
    const enc = fixture('beef.enc');
    expect(detectPs2Format(block(enc, 'Test 1: raw'))).toBe('ps2.raw');
    expect(detectPs2Format(block(enc, 'Test 2: v1 encrypted'))).toBe('ps2.cb');
    expect(detectPs2Format(block(enc, 'Test 3: v7 encrypted'))).toBe('ps2.cb');
    expect(detectPs2Format('no codes here')).toBeUndefined();
    expect(new CodeBreaker().decrypt(0x201f6024, 0)).toEqual([0x201f6024, 0]);
  });
});

describe('raw writes for Memory Diff', () => {
  it('writes whole words as 32-bit codes and loose bytes as 8-bit ones, EE memory only', async () => {
    const { rawWrite } = await import('./formats');
    expect(rawWrite('ee-ram', 0x0010_0000, new Uint8Array([0x78, 0x56, 0x34, 0x12]))).toEqual(['20100000 12345678']);
    expect(rawWrite('ee', 0x8010_0003, new Uint8Array([0xaa, 1, 2, 3, 4]))).toEqual(['00100003 000000AA', '20100004 04030201']);
    expect(rawWrite('iop-ram', 0, new Uint8Array(4))).toBeUndefined();
  });
});
