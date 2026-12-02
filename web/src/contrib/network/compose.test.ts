import { describe, expect, it } from 'vitest';
import { encodeMessage, fixFrame, locatePayload, messageCatalog, parseHex, replacePayload, wrapScert } from './compose';
import { dissect } from './dissect';
import { decrypt, encrypt, hashMatches, sha1 } from './rc4';

const hex = (b: Uint8Array) => Array.from(b, x => x.toString(16).toUpperCase().padStart(2, '0')).join('');
const entry = (protocol: string, name: string) => messageCatalog().find(e => e.protocol === protocol && e.name === name)!;

/** An Ethernet + IPv4 + TCP/UDP frame from the PS2 to a server port, with a placeholder payload. */
function template(proto: 6 | 17, dstPort: number): Uint8Array {
  const l4 = proto === 6 ? [0xc3, 0x50, dstPort >> 8, dstPort & 0xff, 0, 0, 0, 1, 0, 0, 0, 0, 0x50, 0x18, 0x10, 0, 0, 0, 0, 0] : [0x9c, 0x40, dstPort >> 8, dstPort & 0xff, 0, 9, 0, 0];
  const total = 20 + l4.length + 1;
  return Uint8Array.from([0, 1, 2, 3, 4, 5, 0, 4, 0x1f, 0xaa, 0xbb, 0xcc, 8, 0, 0x45, 0, 0, total, 0, 1, 0, 0, 64, proto, 0, 0, 192, 168, 1, 10, 10, 0, 0, 2, ...l4, 0xee]);
}

/** The one's-complement sum over a range plus `initial`, folded: 0xFFFF when a checksum in it is right. */
function verify(b: Uint8Array, start: number, end: number, initial = 0): number {
  let sum = initial;
  for (let i = start; i < end; i += 2) { sum += (b[i] << 8) | (i + 1 < end ? b[i + 1] : 0); }
  while (sum > 0xffff) { sum = (sum & 0xffff) + Math.floor(sum / 0x10000); }
  return sum;
}

describe('the Medius RC4 cipher', () => {
  const key = Uint8Array.from({ length: 64 }, (_, i) => (i * 7 + 3) & 0xff);
  const plain = Uint8Array.from('Medius AccountLogin test payload 0123456789', c => c.charCodeAt(0));

  it('matches Code Designer\'s PS2_RC4.cs', () => {
    // Its Encrypt(key, RcClientSession, plain) on .NET.
    const { cipher, hash } = encrypt(key, 3, plain);
    expect(hex(hash)).toBe('755B1D6E');
    expect(hex(cipher)).toBe('8D51D4B6B21A1C9D2B2911680A02C4A92A3F0FFADEC9F0C95FC0743C0544EDDED44146448377D3461A94BA');
    expect(decrypt(key, hash, cipher)).toEqual(plain);
    expect(hashMatches(plain, hash)).toBe(true);
    expect(hashMatches(decrypt(key.map(b => b ^ 1), hash, cipher), hash)).toBe(false);
  });

  it('has SHA-1 right', () => {
    expect(hex(sha1(Uint8Array.from('abc', c => c.charCodeAt(0))))).toBe('A9993E364706816ABA3E25717850C26C9CD0D89D');
    expect(hex(sha1(new Uint8Array(0)))).toBe('DA39A3EE5E6B4B0D3255BFEF95601890AFD80709');
    expect(hex(sha1(new Uint8Array(64).fill(0x61)))).toBe('0098BA824B5C16427BD7A1122A5A442A25EC644D');
  });
});

describe('the composer', () => {
  it('builds a Medius message the dissector reads back', () => {
    const login = encodeMessage(entry('Lobby', 'AccountLogin'), { 'Message Id': '31', 'Account Name': 'Seal', Password: 'hunter2' });
    expect([...login.subarray(0, 3)]).toEqual([0x01, 0x07, 0x31]);
    const frame = replacePayload(template(6, 10078), wrapScert(0x0b, login));
    const d = dissect(frame);
    expect(d.summary).toMatchObject({ server: 'MAS', info: 'AccountLogin' });
    expect(d.layers.at(-1)!.fields).toContainEqual({ name: 'Account Name', value: 'Seal' });
  });

  it('takes enum values by name, and signed numbers', () => {
    const reply = encodeMessage(entry('Lobby', 'AccountLoginResponse'), { 'Callback Status': 'MediusLoginFailed', 'Account Id': '0x10' });
    const d = dissect(replacePayload(template(6, 10078), wrapScert(0x0a, reply)));
    expect(d.layers.at(-1)!.fields).toContainEqual({ name: 'Callback Status', value: '-995 (MediusLoginFailed)' });
    expect(d.layers.at(-1)!.fields).toContainEqual({ name: 'Account Id', value: '16 (0x10)' });
  });

  it('fills derived sizes and wraps game data for one player', () => {
    const chat = messageCatalog().find(e => e.protocol === 'Game' && e.fields.some(f => f.auto))!;
    const sizeField = chat.fields.find(f => f.auto)!;
    const textField = sizeField.auto!.match(/len\((\w+)\)/)![1];
    const body = encodeMessage(chat, { [textField]: 'hello' });
    expect(body[0]).toBe(2);
    const size = body[2 + sizeField.offset] | (body[3 + sizeField.offset] << 8);
    expect(size).toBe(5 + Number(sizeField.auto!.match(/\+\s*(\d+)/)![1]));

    const record = wrapScert(0x03, encodeMessage(entry('DME', 'ObjectDestroy'), { 'Object Id': '33' }), 2);
    expect([...record]).toEqual([0x03, 6, 0, 2, 0, 0x00, 0x0a, 33, 0]);
    expect(dissect(replacePayload(template(6, 10070), record)).summary.info).toBe('ObjectDestroy #33');
  });

  it('encrypts records the dissector decrypts with the same key', () => {
    const key = Uint8Array.from({ length: 64 }, (_, i) => 255 - i);
    const body = encodeMessage(entry('Lobby', 'SessionBegin'), {});
    const frame = replacePayload(template(6, 10078), wrapScert(0x0b, body, 0, key));
    expect(dissect(frame).summary.info).toBe('RT_MSG_CLIENT_APP_TOSERVER (encrypted)');
    const d = dissect(frame, undefined, [new Uint8Array(64), key]);
    expect(d.summary.info).toBe('SessionBegin');
    expect(d.layers.find(l => l.label.startsWith('SCERT'))!.fields).toContainEqual(expect.objectContaining({ value: expect.stringMatching(/decrypted with session key 2/) }));
  });

  it('keeps IPv4, TCP and UDP lengths and checksums right', () => {
    for (const proto of [6, 17] as const) {
      const f = replacePayload(template(proto, 10069), parseHex('01 02 03 04 05'));
      const at = locatePayload(f)!;
      expect(at.length).toBe(5);
      expect((f[16] << 8) | f[17]).toBe(f.length - 14);
      expect(verify(f, 14, 34)).toBe(0xffff);
      const l4Len = f.length - 34;
      expect(verify(f, 34, f.length, verify(f, 26, 34) + proto + l4Len)).toBe(0xffff);
    }
    // A minimum-size frame keeps its shorter IPv4 length (the rest is padding).
    const padded = new Uint8Array(60);
    padded.set(template(17, 53));
    expect((fixFrame(padded)[16] << 8) | padded[17]).toBe(29);
    expect(() => replacePayload(new Uint8Array(20), new Uint8Array(1))).toThrow(/not IPv4 TCP or UDP/);
    expect(() => parseHex('0x1')).toThrow(/not hex/);
  });

  it('lists every protocol\'s messages', () => {
    const counts = new Map<string, number>();
    for (const e of messageCatalog()) { counts.set(e.protocol, (counts.get(e.protocol) ?? 0) + 1); }
    expect(counts.get('SCERT')).toBeGreaterThan(50);
    expect(counts.get('Lobby')).toBeGreaterThan(200);
    expect(counts.get('DME')).toBe(6);
    expect(counts.get('Game')).toBe(26);
    expect(entry('Lobby', 'GetUniverse').id).toBe(0x64);
  });
});
