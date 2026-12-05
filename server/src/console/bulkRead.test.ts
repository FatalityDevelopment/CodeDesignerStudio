import assert from 'node:assert/strict';
import { test } from 'node:test';
import { bulkRead, type ReadChunk } from './bulkRead.ts';

const memory = Buffer.from(Array.from({ length: 1000 }, (_, i) => i & 0xff));

test('reads a range in chunks, in order, from any address', async () => {
  const asked: Array<[number, number]> = [];
  const read: ReadChunk = async (address, length) => {
    asked.push([address, length]);
    return { data: memory.subarray(address, address + length), unreadable: [] };
  };
  const out = await bulkRead(read, 10, 950, 100, 3);
  assert.deepEqual(out, memory.subarray(10, 960));
  assert.equal(asked.length, 10);
  assert.deepEqual(asked.map(a => a[1]).at(-1), 50);
});

test('unreadable bytes read as zero, even when the emulator sent something there', async () => {
  const read: ReadChunk = async (address, length) => ({
    data: memory.subarray(address, address + length),
    unreadable: address === 100 ? [{ offset: 10, length: 5 }] : [],
  });
  const out = await bulkRead(read, 0, 300, 100, 2);
  assert.deepEqual([...out.subarray(108, 117)], [108, 109, 0, 0, 0, 0, 0, 115, 116]);
});

test('a short reply leaves the rest zero', async () => {
  const out = await bulkRead(async () => ({ data: Buffer.from([1, 2]), unreadable: [] }), 0, 4, 4, 1);
  assert.deepEqual([...out], [1, 2, 0, 0]);
});

test('refuses nonsense ranges', async () => {
  const read: ReadChunk = async () => ({ data: Buffer.alloc(0), unreadable: [] });
  await assert.rejects(bulkRead(read, -1, 4));
  await assert.rejects(bulkRead(read, 0, 2 ** 40));
});
