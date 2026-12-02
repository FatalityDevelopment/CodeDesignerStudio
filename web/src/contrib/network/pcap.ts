// .pcap files, as Code Designer's packet viewer read and wrote them. Saved captures use the Linux "cooked" link
// type (SLL, 113), whose packet type field keeps each frame's direction, and still open in Wireshark. Opening also
// takes plain Ethernet captures (link type 1), where the direction is worked out from the server ports.

/** A frame and which way it went. */
export interface CapturedFrame {
  /** 'tx': sent by the PS2; 'rx': received by it. */
  direction: 'tx' | 'rx';
  /** Microseconds since the Unix epoch. */
  timestampUs: number;
  /** The Ethernet frame. */
  data: Uint8Array;
}

const MAGIC_US = 0xa1b2c3d4;
const MAGIC_NS = 0xa1b23c4d;
const LINKTYPE_ETHERNET = 1;
const LINKTYPE_SLL = 113;
/** SLL packet types: received by this host, and sent by it. */
const SLL_HOST = 0;
const SLL_OUTGOING = 4;

/** The frames in a .pcap file. `serverPorts` says which way an Ethernet capture's frames went. */
export function readPcap(file: Uint8Array, serverPorts: Set<number>): CapturedFrame[] {
  if (file.length < 24) { throw new Error('This is not a capture file: it is too short.'); }
  const view = new DataView(file.buffer, file.byteOffset, file.byteLength);
  const magicLe = view.getUint32(0, true);
  const magicBe = view.getUint32(0, false);
  const little = magicLe === MAGIC_US || magicLe === MAGIC_NS;
  if (!little && magicBe !== MAGIC_US && magicBe !== MAGIC_NS) {
    throw new Error('This is not a .pcap file (pcapng files need saving as .pcap from Wireshark first).');
  }
  const nanos = (little ? magicLe : magicBe) === MAGIC_NS;
  const u32 = (o: number) => view.getUint32(o, little);
  const linkType = u32(20) & 0xffff;
  if (linkType !== LINKTYPE_ETHERNET && linkType !== LINKTYPE_SLL) {
    throw new Error(`This capture's link type is ${linkType}; only Ethernet (1) and Linux cooked (113) captures open here.`);
  }
  const frames: CapturedFrame[] = [];
  for (let off = 24; off + 16 <= file.length;) {
    const seconds = u32(off);
    const fraction = u32(off + 4);
    const length = u32(off + 8);
    off += 16;
    if (off + length > file.length) { break; }
    const bytes = file.slice(off, off + length);
    off += length;
    const timestampUs = seconds * 1_000_000 + (nanos ? Math.floor(fraction / 1000) : fraction);
    frames.push(linkType === LINKTYPE_SLL ? fromSll(bytes, timestampUs) : { direction: directionFromPorts(bytes, serverPorts), timestampUs, data: bytes });
  }
  return frames;
}

/** A .pcap file of these frames (SLL, microseconds, little-endian). */
export function writePcap(frames: CapturedFrame[]): Uint8Array {
  const records = frames.map(f => toSll(f.data, f.direction));
  const out = new Uint8Array(24 + records.reduce((n, r) => n + 16 + r.length, 0));
  const view = new DataView(out.buffer);
  view.setUint32(0, MAGIC_US, true);
  view.setUint16(4, 2, true);
  view.setUint16(6, 4, true);
  view.setUint32(16, 65535, true);
  view.setUint32(20, LINKTYPE_SLL, true);
  let off = 24;
  frames.forEach((f, i) => {
    const r = records[i];
    view.setUint32(off, Math.floor(f.timestampUs / 1_000_000), true);
    view.setUint32(off + 4, f.timestampUs % 1_000_000, true);
    view.setUint32(off + 8, r.length, true);
    view.setUint32(off + 12, r.length, true);
    out.set(r, off + 16);
    off += 16 + r.length;
  });
  return out;
}

/**
 * An Ethernet frame as an SLL record: [packet type][ARPHRD_ETHER][address length 6][source MAC + 2 zero bytes]
 * [EtherType], then the frame after its Ethernet header. The destination MAC is not kept.
 */
function toSll(frame: Uint8Array, direction: 'tx' | 'rx'): Uint8Array {
  const type = direction === 'tx' ? SLL_OUTGOING : SLL_HOST;
  if (frame.length < 14) {
    const short = new Uint8Array(16 + frame.length);
    const v = new DataView(short.buffer);
    v.setUint16(0, type);
    v.setUint16(2, 1);
    v.setUint16(4, Math.min(frame.length, 8));
    short.set(frame.subarray(0, 8), 6);
    return short;
  }
  const out = new Uint8Array(16 + frame.length - 14);
  const v = new DataView(out.buffer);
  v.setUint16(0, type);
  v.setUint16(2, 1);
  v.setUint16(4, 6);
  out.set(frame.subarray(6, 12), 6);
  out.set(frame.subarray(12, 14), 14);
  out.set(frame.subarray(14), 16);
  return out;
}

/** An SLL record back as an Ethernet frame, with a zero destination MAC. */
function fromSll(record: Uint8Array, timestampUs: number): CapturedFrame {
  if (record.length < 16) { return { direction: 'tx', timestampUs, data: record }; }
  const type = (record[0] << 8) | record[1];
  const frame = new Uint8Array(14 + record.length - 16);
  frame.set(record.subarray(6, 12), 6);
  frame.set(record.subarray(14, 16), 12);
  frame.set(record.subarray(16), 14);
  return { direction: type === SLL_OUTGOING ? 'tx' : 'rx', timestampUs, data: frame };
}

/** From a server port: received by the PS2. To one (or anything else): sent by it. */
function directionFromPorts(frame: Uint8Array, serverPorts: Set<number>): 'tx' | 'rx' {
  if (frame.length < 34 || frame[12] !== 0x08 || frame[13] !== 0x00) { return 'tx'; }
  const ihl = (frame[14] & 0xf) * 4;
  const proto = frame[23];
  const at = 14 + ihl;
  if ((proto === 6 || proto === 17) && frame.length >= at + 4) {
    const src = (frame[at] << 8) | frame[at + 1];
    const dst = (frame[at + 2] << 8) | frame[at + 3];
    if (serverPorts.has(src)) { return 'rx'; }
    if (serverPorts.has(dst)) { return 'tx'; }
  }
  return 'tx';
}
