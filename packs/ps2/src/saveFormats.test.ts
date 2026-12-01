import { describe, expect, it } from 'vitest';
import { MemoryCard } from './memcard';
import { cbsCrypt, readSave, saveFormatOf, saveFromFiles } from './saveFormats';

/** A two-file save compressed by mymc+'s LZARI encoder (lzari.py), to check the decoder against. */
const MAX_FIXTURE = 'UHMyUG93ZXJTYXZlAAAAAEJBU0xVUy0xMjM0NVRFU1QAAAAAAAAAAAAAAAAAAAAAVGVzdAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACMAQAAAgAAADgGAAD//Vh/Glf7jbNhpgZHf9gTMP/fSFfUlMoJhqGbq6v629o6WzKHlHSVQA8iLFEHA1z5CfyyRENeaTXYZvuH7X+8psMeAkqmhBXyhbhJO2PHCT6g8EfUOZvzFLYfoj6sMD2MZ2D4I1m4gJvB40yn1j15SZfoy3KVDShIgoHDRWkBkVNlCsTeZCuZV7MfvwJ66GGDfrR/pB18aqWzVX43+3pAFvsctAlHtxdN/YATzsrshR4xitUXXCZD4yzrWH0RGANQhJOtQTxNX4vHokCoE8TToL3U8WdG7U9RXwfs9shOSSkQnQ2NNWlXcVs5wofMurB0L9x4l8SFHtZrMvepSHsXIbUeABSARjFCImDnvonpRY8mJmQgstLNk1q88vK6EGMZhlTcXHtbpabx56xCJYiav1u0fq9OwEvWLhV6CaR6YboAH9tqBMtSSQLmzuhufnQOmBBOu2ZjUxLbxZbJyfWr8eB9QODdG92BG/A4utkrHA04/Dxca78VJzqF6Dl+iW0AuU/z99+3QA==';

async function deflate(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([data as BlobPart]).stream().pipeThrough(new CompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

const FILE = 0x8417;
const DIR = 0x8427;
const when = new Date(Date.UTC(2004, 10, 2, 3, 30, 15));
const icon = Uint8Array.from({ length: 300 }, (_, i) => i & 0xff);
const data = new TextEncoder().encode('save data '.repeat(50));

const ascii = (s: string, length: number) => { const b = new Uint8Array(length); for (let i = 0; i < s.length; i++) { b[i] = s.charCodeAt(i); } return b; };
const le32 = (v: number) => Uint8Array.of(v, v >> 8, v >> 16, v >>> 24);
const le16 = (v: number) => Uint8Array.of(v, v >> 8);
/** The card's time of day (Japan time). */
const tod = (d: Date) => { const j = new Date(d.getTime() + 9 * 3600_000); return Uint8Array.of(0, j.getUTCSeconds(), j.getUTCMinutes(), j.getUTCHours(), j.getUTCDate(), j.getUTCMonth() + 1, j.getUTCFullYear() & 0xff, j.getUTCFullYear() >> 8); };
const cat = (...parts: Uint8Array[]) => { const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0)); let at = 0; for (const p of parts) { out.set(p, at); at += p.length; } return out; };

const files: Array<[string, Uint8Array]> = [['icon.sys', icon], ['DATA', data]];

function expectSave(save: Awaited<ReturnType<typeof readSave>>, name: string, times = true) {
  expect(save.name).toBe(name);
  expect(save.files.map(f => f.name)).toEqual(['icon.sys', 'DATA']);
  expect([...save.files[0].data]).toEqual([...icon]);
  expect([...save.files[1].data]).toEqual([...data]);
  if (times) { expect(save.files[1].modified.getTime()).toBe(when.getTime()); }
}

describe('PS2 save files', () => {
  it('read Action Replay Max saves (LZARI, checked against mymc+\'s compressor)', async () => {
    const max = Uint8Array.from(atob(MAX_FIXTURE), c => c.charCodeAt(0));
    expect(saveFormatOf(max)).toBe('max');
    const save = await readSave(max);
    expect(save.name).toBe('BASLUS-12345TEST');
    expect(save.files.map(f => [f.name, f.data.length])).toEqual([['icon.sys', 768], ['DATA', 740]]);
    expect([...save.files[0].data.subarray(0, 256)]).toEqual(Array.from({ length: 256 }, (_, i) => i));
    expect(new TextDecoder().decode(save.files[1].data.subarray(0, 22))).toBe('hello save hello save ');
    expect(save.files[1].data[739]).toBe(7);
  });

  it('read CodeBreaker saves (RC4, then zlib)', async () => {
    const body = cat(...files.flatMap(([n, d]) => [cat(tod(when), tod(when), le32(d.length), le16(FILE), new Uint8Array(10), ascii(n, 32)), d]));
    const packed = cbsCrypt(await deflate(body));
    const hlen = 92 + 32;
    const header = cat(ascii('CFU', 4), le32(0x1f), le32(hlen), le32(body.length), le32(hlen + packed.length),
      ascii('BESLES-99999SAVE', 32), tod(when), tod(when), new Uint8Array(8), le32(DIR), new Uint8Array(12), ascii('Title', 32));
    expect(header.length).toBe(hlen);
    expect([...cbsCrypt(cbsCrypt(body))]).toEqual([...body]);
    expectSave(await readSave(cat(header, packed)), 'BESLES-99999SAVE');
  });

  it('read SharkPort and X-Port saves (byte-swapped modes)', async () => {
    const swap = (mode: number) => le16(((mode & 0xff) << 8) | (mode >> 8));
    const entry = (n: string, length: number, mode: number) => cat(le16(98), ascii(n, 64), le32(length), new Uint8Array(8), swap(mode), new Uint8Array(2), tod(when), tod(when));
    const long = (s: string) => cat(le32(s.length), ascii(s, s.length));
    const body = cat(entry('BASLUS-11111XPRT', files.length + 2, DIR), ...files.flatMap(([n, d]) => [entry(n, d.length, FILE), d]));
    const sps = cat(ascii('\x0d\0\0\0SharkPortSave', 17), le32(0), long('BASLUS-11111XPRT'), long('date'), long('comment'), le32(body.length), body, le32(0));
    expect(saveFormatOf(sps)).toBe('sps');
    expectSave(await readSave(sps), 'BASLUS-11111XPRT');
  });

  it('read the PS3\'s exports of PS2 saves', async () => {
    const info = (n: string, size: number, mode: number) => cat(tod(when), tod(when), le32(size), le32(mode), ascii(n, 32));
    const headerLength = 64 + 40 + 56 + files.length * 60;
    let at = headerLength;
    const offsets = files.map(([, d]) => { const o = at; at += d.length; return o; });
    const psv = cat(
      ascii('\0VSP', 4), le32(0), new Uint8Array(40 + 8), le32(0x2c), le32(2),
      new Uint8Array(36), le32(files.length),
      info('BESCES-50000PS3', 0, DIR),
      ...files.map(([n, d], i) => cat(info(n, d.length, FILE), le32(offsets[i]))),
      ...files.map(([, d]) => d));
    expectSave(await readSave(psv), 'BESCES-50000PS3');
  });

  it('read .psu saves and folders, and refuse what is no save', async () => {
    const card = new MemoryCard(MemoryCard.format());
    card.importSave(saveFromFiles('BASLUS-22222FOLD', [...files.map(([name, d]) => ({ name, data: d })), { name: '_pcsx2_index', data: new Uint8Array(1) }]));
    expect(card.saves()[0].files.map(f => f.name)).toEqual(['icon.sys', 'DATA']);
    const psu = card.exportPsu('BASLUS-22222FOLD');
    expect(saveFormatOf(psu)).toBe('psu');
    expectSave(await readSave(psu), 'BASLUS-22222FOLD', false);
    await expect(readSave(new Uint8Array(4000))).rejects.toThrow(/not a PS2 save/);
    expect(() => saveFromFiles('EMPTY', [])).toThrow(/no files/);
  });
});
