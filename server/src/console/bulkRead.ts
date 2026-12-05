// A large range of a memory space read in one go, for searches over a whole RAM: the emulator is asked in chunks
// (several at once, each under gRPC's 4 MiB message limit) with bytes kept as buffers, and the browser gets the
// bytes raw instead of as base64 JSON a megabyte at a time. Bytes the emulator could not read are zero.

/** Bytes per Memory.Read: well under gRPC's default 4 MiB message limit. */
export const BULK_CHUNK = 2 << 20;
/** Reads in flight at once. */
export const BULK_PARALLEL = 8;
/** The most one bulk read returns. */
export const BULK_MAX = 512 << 20;

export interface ChunkReply { data: Uint8Array; unreadable: Array<{ offset: number; length: number }> }
export type ReadChunk = (address: number, length: number) => Promise<ChunkReply>;

/** Reads `length` bytes from `address` through `read`, a chunk at a time, BULK_PARALLEL at once. */
export async function bulkRead(read: ReadChunk, address: number, length: number, chunk = BULK_CHUNK, parallel = BULK_PARALLEL): Promise<Buffer> {
  if (!Number.isSafeInteger(address) || address < 0 || !Number.isSafeInteger(length) || length < 0 || length > BULK_MAX) {
    throw new RangeError(`A bulk read is 0 to ${BULK_MAX} bytes from a non-negative address.`);
  }
  const out = Buffer.alloc(length);
  const count = Math.ceil(length / chunk);
  let next = 0;
  const worker = async () => {
    while (next < count) {
      const offset = next++ * chunk;
      const size = Math.min(chunk, length - offset);
      const reply = await read(address + offset, size);
      out.set(reply.data.subarray(0, size), offset);
      for (const u of reply.unreadable ?? []) {
        const from = Math.max(0, Number(u.offset));
        out.fill(0, offset + Math.min(from, size), offset + Math.min(from + Number(u.length), size));
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(parallel, count) }, worker));
  return out;
}
