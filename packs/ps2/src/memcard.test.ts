import { describe, expect, it } from 'vitest';
import { ECC_TABLE, ecc128, iconSysTitle, MemoryCard, MemoryCardError, packEntry, pageSpare, parseEntry, readPsu } from './memcard';

const DIR = 0x8427;
const FILE = 0x8417;
const when = new Date(Date.UTC(2004, 10, 2, 12, 30, 15));

function psu(name: string, files: Array<[string, Uint8Array]>): Uint8Array {
  const e = (n: string, mode: number, length: number) => packEntry({ mode, length, created: when, cluster: 0, parentEntry: 0, modified: when, attr: 0, name: n });
  const parts = [e(name, DIR, files.length + 2), e('.', DIR, 0), e('..', 0xa426, 0)];
  for (const [n, data] of files) {
    parts.push(e(n, FILE, data.length));
    const padded = new Uint8Array(Math.ceil(data.length / 1024) * 1024);
    padded.set(data);
    parts.push(padded);
  }
  const out = new Uint8Array(parts.reduce((s, p) => s + p.length, 0));
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}

const bytes = (n: number, seed: number) => Uint8Array.from({ length: n }, (_, i) => (i * 31 + seed) & 0xff);
/** Bytes as hex, to compare: toEqual walks a typed array value by value (seconds for a save's 70 KB). */
const hex = (b: Uint8Array) => Array.from(b, x => x.toString(16).padStart(2, '0')).join('');

describe('PS2 memory cards', () => {
  it('compute the ECC as the PS2 (PCSX2) does', () => {
    expect([...ECC_TABLE.subarray(0, 16)]).toEqual([0x00, 0x87, 0x96, 0x11, 0xa5, 0x22, 0x33, 0xb4, 0xb4, 0x33, 0x22, 0xa5, 0x11, 0x96, 0x87, 0x00]);
    expect([...ECC_TABLE.subarray(16, 20)]).toEqual([0xc3, 0x44, 0x55, 0xd2]);
    expect([...ECC_TABLE.subarray(240, 256)]).toEqual([...ECC_TABLE.subarray(0, 16)]);
    // All-0xFF data (an erased page) and all-zero data.
    expect(ecc128(new Uint8Array(128).fill(0xff))).toEqual([0x77, 0x7f, 0x7f]);
    expect(ecc128(new Uint8Array(128))).toEqual([0x77, 0x7f, 0x7f]);
    expect([...pageSpare(new Uint8Array(512)).subarray(12)]).toEqual([0, 0, 0, 0]);
  });

  it('format an empty 8 MB card with ECC', () => {
    const image = MemoryCard.format();
    expect(image.length).toBe(8_650_752);
    const card = new MemoryCard(image);
    expect(card.hasEcc).toBe(true);
    expect(card.saves()).toEqual([]);
    // 8135 allocatable clusters (as a PS2-formatted card), all free but the root folder's.
    expect(card.space()).toEqual({ total: 8135 * 1024, free: 8134 * 1024 });
    expect(new MemoryCard(MemoryCard.format({ ecc: false })).hasEcc).toBe(false);
  });

  it('refuse what is not a card', () => {
    expect(() => new MemoryCard(new Uint8Array(8_650_752).fill(0xff))).toThrow(/not formatted/);
    expect(() => new MemoryCard(new Uint8Array(1024).fill(7))).toThrow(MemoryCardError);
  });

  it('import, read, export and delete saves', () => {
    const card = new MemoryCard(MemoryCard.format());
    const free = card.space().free;
    const icon = bytes(964, 1);
    const data = bytes(70_000, 2);
    expect(card.importPsu(psu('BASCUS-97434SOCOM2', [['icon.sys', icon], ['SOCOM2', data], ['empty', new Uint8Array(0)]]))).toBe('BASCUS-97434SOCOM2');
    const [save] = card.saves();
    expect(save.name).toBe('BASCUS-97434SOCOM2');
    expect(save.files.map(f => [f.name, f.size])).toEqual([['icon.sys', 964], ['SOCOM2', 70_000], ['empty', 0]]);
    expect(save.modified.getTime()).toBe(when.getTime());
    // The folder (five 512-byte entries: 3 clusters), 1 for icon.sys, 69 for the data.
    expect(save.sizeOnCard).toBe((3 + 1 + 69) * 1024);
    // The root folder's third entry takes it into a second cluster, which it keeps.
    const rootGrowth = 1024;
    expect(card.space().free).toBe(free - save.sizeOnCard - rootGrowth);
    expect(hex(card.readFile('bascus-97434socom2', 'SOCOM2'))).toBe(hex(data));

    // Re-read from the bytes alone: the FAT and directories were written back.
    const again = new MemoryCard(card.image);
    expect(hex(again.readFile('BASCUS-97434SOCOM2', 'icon.sys'))).toBe(hex(icon));

    // Export, then import onto another card.
    const exported = card.exportPsu('BASCUS-97434SOCOM2');
    expect(readPsu(exported).files.map(f => f.name)).toEqual(['icon.sys', 'SOCOM2', 'empty']);
    const other = new MemoryCard(MemoryCard.format());
    other.importPsu(exported);
    expect(hex(other.readFile('BASCUS-97434SOCOM2', 'SOCOM2'))).toBe(hex(data));

    expect(() => card.importPsu(exported)).toThrow(/already on this card/);
    card.importPsu(exported, { overwrite: true });
    expect(card.saves().length).toBe(1);

    card.deleteSave('BASCUS-97434SOCOM2');
    expect(card.saves()).toEqual([]);
    expect(card.space().free).toBe(free - rootGrowth);
    expect(() => card.deleteSave('BASCUS-97434SOCOM2')).toThrow(/not on this card/);
  });

  it('keep every written page\'s ECC right', () => {
    const card = new MemoryCard(MemoryCard.format());
    card.importPsu(psu('SAVE', [['a', bytes(5000, 3)]]));
    const image = card.image;
    for (let page = 0; page < 16384; page++) {
      const at = page * 528;
      const data = image.subarray(at, at + 512);
      if (data.every(b => b === 0xff)) { continue; }
      expect([...image.subarray(at + 512, at + 528)]).toEqual([...pageSpare(data)]);
    }
  });

  it('fill the card, then say it is full', () => {
    const card = new MemoryCard(MemoryCard.format());
    card.importPsu(psu('BIG', [['data', new Uint8Array(8000 * 1024)]]));
    expect(() => card.importPsu(psu('MORE', [['data', new Uint8Array(200 * 1024)]]))).toThrow(/KiB free/);
  });

  it('read entries, dates and icon.sys titles', () => {
    const e = parseEntry(packEntry({ mode: FILE, length: 12, created: when, cluster: 5, parentEntry: 0, modified: when, attr: 0, name: 'icon.sys' }));
    expect(e).toMatchObject({ mode: FILE, length: 12, cluster: 5, name: 'icon.sys' });
    expect(e.created.getTime()).toBe(when.getTime());
    const iconSys = new Uint8Array(964);
    iconSys.set([0x50, 0x53, 0x32, 0x44]); // PS2D
    // "ＳＯＣＯＭ" then "II" (full-width, Shift-JIS), split after the first line.
    const title = [0x82, 0x72, 0x82, 0x6e, 0x82, 0x62, 0x82, 0x6e, 0x82, 0x6c, 0x82, 0x68, 0x82, 0x68];
    iconSys.set(title, 0xc0);
    iconSys[6] = 10;
    expect(iconSysTitle(iconSys)).toBe('SOCOM II');
    expect(iconSysTitle(new Uint8Array(964))).toBeUndefined();
  });
});
