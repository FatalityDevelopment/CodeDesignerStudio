import { describe, expect, it } from 'vitest';
import { cachedReader, HddError, HddImage, parsePs2xIconSys, SECTOR, type DiskReader } from './hdd';

const ZONE = 8192;

/** A sparse disk: what was written, zeros elsewhere. */
function sparseDisk(size: number) {
  const chunks: Array<{ at: number; bytes: Uint8Array }> = [];
  const disk: DiskReader & { write(at: number, bytes: Uint8Array): void } = {
    size,
    write(at, bytes) { chunks.push({ at, bytes }); },
    async read(offset, length) {
      const out = new Uint8Array(Math.max(0, Math.min(length, size - offset)));
      for (const c of chunks) {
        const from = Math.max(offset, c.at);
        const to = Math.min(offset + out.length, c.at + c.bytes.length);
        if (from < to) { out.set(c.bytes.subarray(from - c.at, to - c.at), from - offset); }
      }
      return out;
    },
  };
  return disk;
}

function bytes(n: number, fill: (v: DataView, b: Uint8Array) => void): Uint8Array {
  const b = new Uint8Array(n);
  fill(new DataView(b.buffer), b);
  return b;
}
const ascii = (b: Uint8Array, at: number, s: string) => { for (let i = 0; i < s.length; i++) { b[at + i] = s.charCodeAt(i); } };
const time = (v: DataView, at: number) => { v.setUint8(at + 1, 30); v.setUint8(at + 2, 15); v.setUint8(at + 3, 21); v.setUint8(at + 4, 12); v.setUint8(at + 5, 8); v.setUint16(at + 6, 2017, true); };

function apa(id: string, sector: number, length: number, next: number, flags = 0): Uint8Array {
  return bytes(1024, (v, b) => {
    v.setUint32(4, 0x0041_5041, true);
    v.setUint32(8, next, true);
    ascii(b, 0x10, id);
    v.setUint32(0x40, sector, true);
    v.setUint32(0x44, length, true);
    v.setUint16(0x48, id ? 0x100 : 0, true);
    v.setUint16(0x4a, flags, true);
    time(v, 0x50);
  });
}

function inode(mode: number, size: number, data: Array<[number, number]>): Uint8Array {
  return bytes(1024, v => {
    data.forEach(([number, count], i) => { v.setUint32(0x30 + i * 8, number, true); v.setUint16(0x36 + i * 8, count, true); });
    v.setUint16(0x3b8, mode, true);
    time(v, 0x3d0);
    v.setUint32(0x3d8, size, true);
    v.setUint32(0x3e4, data.length + 1, true);
  });
}

function dirent(ref: number, name: string, room = 0): Uint8Array {
  const len = room || Math.ceil((8 + name.length) / 4) * 4;
  return bytes(len, (v, b) => {
    v.setUint32(0, ref, true);
    b[5] = name.length;
    v.setUint16(6, len, true);
    ascii(b, 8, name);
  });
}

/** A disk with two partitions: PP.TEST (an attribute area and a PFS with a file and a folder) and a sub-partition. */
function testDisk() {
  const part = 1024;
  const disk = sparseDisk((part + 20000) * SECTOR);
  disk.write(0, apa('__mbr', 0, 1024, part));
  disk.write(part * SECTOR, apa('PP.TEST', part, 16384, part + 16384));
  disk.write((part + 16384) * SECTOR, apa('PP.TEST', part + 16384, 1024, 0, 1)); // its sub-partition
  const area = (part * SECTOR) + 0x1000;
  disk.write(area, bytes(512, (v, b) => {
    ascii(b, 0, 'PS2ICON3D');
    v.setUint32(0x10, 0x200, true); v.setUint32(0x14, 5, true); // system.cnf
    v.setUint32(0x18, 0x400, true); v.setUint32(0x1c, 60, true); // icon.sys
  }));
  disk.write(area + 0x200, new TextEncoder().encode('BOOT2'));
  disk.write(area + 0x400, new TextEncoder().encode('PS2X\r\ntitle0 = Test\r\ntitle1=Game\r\nbgcol0 = 1, 2, 3\r\n'));
  const zone = (n: number) => part * SECTOR + n * ZONE;
  disk.write((part + 8192) * SECTOR, bytes(512, v => {
    v.setUint32(0, 0x5046_5300, true);
    v.setUint32(16, ZONE, true);
    v.setUint32(32, 2, true); v.setUint16(38, 1, true); // root inode: zone 2
  }));
  const dir = new Uint8Array([...dirent(2, '.'), ...dirent(2, '..'), ...dirent(4, 'hello.bin'), ...dirent(6, 'SAVES', 32)]);
  disk.write(zone(2), inode(0x11ff, dir.length, [[3, 1]]));
  disk.write(zone(3), dir);
  disk.write(zone(4), inode(0x21ff, 10000, [[7, 2]]));
  disk.write(zone(7), new Uint8Array(10000).map((_, i) => i & 0xff));
  disk.write(zone(6), inode(0x11ff, 0, []));
  return disk;
}

describe('PS2 hard disk images', () => {
  it('lists the main partitions, not sub-partitions', async () => {
    const hdd = await HddImage.open(testDisk());
    expect(hdd.partitions.map(p => p.id)).toEqual(['PP.TEST']);
    expect(hdd.partitions[0].created.toISOString()).toBe('2017-08-12T12:15:30.000Z');
  });

  it('reads the attribute area\'s files', async () => {
    const hdd = await HddImage.open(testDisk());
    const p = hdd.partition('pp.test');
    const files = await hdd.headerFiles(p);
    expect(files.map(f => f.name)).toEqual(['system.cnf', 'icon.sys']);
    expect(new TextDecoder().decode(await hdd.readHeaderFile(p, files[0]))).toBe('BOOT2');
  });

  it('lists and reads PFS folders and files', async () => {
    const hdd = await HddImage.open(testDisk());
    const fs = (await hdd.pfs(hdd.partitions[0]))!;
    const root = await fs.list();
    expect(root.map(e => [e.name, e.directory, e.size])).toEqual([['SAVES', true, 0], ['hello.bin', false, 10000]]);
    const data = await fs.read(['HELLO.BIN']);
    expect(data.length).toBe(10000);
    expect(data[9999]).toBe(9999 & 0xff);
    expect(await fs.list(['SAVES'])).toEqual([]);
    await expect(fs.read(['nope'])).rejects.toThrow(HddError);
    await expect(fs.read(['SAVES'])).rejects.toThrow(/folder/);
  });

  it('refuses what is not an APA disk', async () => {
    await expect(HddImage.open(sparseDisk(4096))).rejects.toThrow(/APA/);
  });

  it('reads the text icon.sys of installed games', () => {
    const sys = parsePs2xIconSys(new TextEncoder().encode('PS2X\r\ntitle0 = SOCOM II\r\ntitle1 = U.S. NAVY SEALS\r\nbgcola = 64\r\nbgcol1 = 80, 80, 80\r\nlightdir1 =  0.0, -0.4, -1.5\r\nlightcolamb = 64, 64, 64\r\n'),
      { normal: 'list.ico', delete: 'del.ico' })!;
    expect(sys.title).toBe('SOCOM II U.S. NAVY SEALS');
    expect(sys.backgroundAlpha).toBe(64);
    expect(sys.background[1]).toEqual([80, 80, 80]);
    expect(sys.lightDirections[1]).toEqual([0, -0.4, -1.5]);
    expect(sys.ambient).toEqual([0.5, 0.5, 0.5]);
    expect(sys.iconFiles).toEqual({ normal: 'list.ico', copy: 'list.ico', delete: 'del.ico' });
    expect(parsePs2xIconSys(new Uint8Array([1, 2, 3]), { normal: '', delete: '' })).toBeUndefined();
  });
});

describe('the cached reader', () => {
  it('serves small reads from 64 KiB chunks and large ones directly', async () => {
    const data = new Uint8Array(300_000).map((_, i) => i * 7);
    const asked: Array<[number, number]> = [];
    const r = cachedReader(data.length, async (o, l) => { asked.push([o, l]); return data.slice(o, o + l); }, 2);
    expect(Array.from(await r.read(65_530, 10))).toEqual(Array.from(data.subarray(65_530, 65_540)));
    expect(asked).toEqual([[0, 65536], [65536, 65536]]);
    await r.read(10, 4);
    expect(asked.length).toBe(2);
    expect((await r.read(299_990, 100)).length).toBe(10);
    expect((await r.read(0, 280_000)).length).toBe(280_000);
    expect(asked.at(-1)).toEqual([0, 280_000]);
  });
});
