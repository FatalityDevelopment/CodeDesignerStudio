// Decodes a captured Ethernet frame into layers, as Wireshark does: Ethernet, ARP or IPv4, ICMP, TCP or UDP, and
// then what PS2 online games send over them: DHCP and DNS, DNAS's TLS connection, and the SCEA Medius servers'
// SCERT records with the Medius lobby, DME and SOCOM II game messages inside. Every layer it can explain says what
// it is for (explain.ts).
//
// A port of Code Designer's PacketDissector.cs (CodeDesigner.Ps2.Multiplayer), which the old packet viewer used
// through its bridge: the same labels, colours and field decoding, so captures read the same in both.

import {
  CLASS_ABOUT, DHCP_TYPES, DME_ABOUT, SCERT_ABOUT, SSL2_HELLO_ABOUT, TLS_ABOUT, TLS_CONTENT, TLS_HANDSHAKE,
  hostAbout, mediusAbout, phaseAbout, scertAbout,
} from './explain';
import {
  DmeAppMessageId, ENUMS, MEDIUS_SCHEMAS, MediusDmeMessageIds, MediusLobbyExtMessageId, MediusLobbyMessageId, NetMessageClass,
  RT_MSG_TYPE, SCERT_SCHEMAS, type PayloadField,
} from './mediusTables';
import { decrypt, hashMatches } from './rc4';
import { GAME_MESSAGES, OBJECT_CLASSES, type GameMessage, type ObjectClass } from './socom2Catalog';

export interface Field { name: string; value: string }

export interface Layer {
  label: string;
  /** The protocol's accent colour. */
  color: string;
  /** The bytes the layer covers in the frame, for highlighting. */
  offset: number;
  length: number;
  fields: Field[];
  /** What this layer or message is for, when known. */
  about?: string;
}

/** A frame in one line, for the packet table. */
export interface Summary {
  protocol: string;
  /** The server the frame is to or from (MUIS, MAS, MLS, DME, NAT, DNAS, DNS), or ''. */
  server: string;
  source: string;
  destination: string;
  info: string;
  /** Message names, for searching. */
  messages: string[];
  /** What the frame is for: its innermost explained layer. */
  about: string;
}

export interface Dissection { layers: Layer[]; summary: Summary }

// ── Ports ────────────────────────────────────────────────────────────────────

export interface ServerPort { port: number; name: string; scert: boolean }

/** The ports Code Designer's multiplayer server listens on by default. */
export const DEFAULT_PORTS: ServerPort[] = [
  { port: 10071, name: 'MUIS', scert: true },
  { port: 10078, name: 'MAS', scert: true },
  { port: 10075, name: 'MLS', scert: true },
  { port: 10070, name: 'DME', scert: true },
  { port: 10069, name: 'NAT', scert: true },
  { port: 443, name: 'DNAS', scert: false },
  { port: 53, name: 'DNS', scert: false },
];

export class PortMap {
  private readonly names = new Map<number, string>();
  private readonly scert = new Set<number>();

  constructor(ports: ServerPort[] = DEFAULT_PORTS) {
    for (const p of ports) {
      this.names.set(p.port, p.name);
      if (p.scert) { this.scert.add(p.port); }
    }
  }

  /** The server for a port pair, preferring the destination (DNS replies come from port 53). */
  server(src: number, dst: number): string {
    if (this.names.get(src) === 'DNS') { return 'DNS'; }
    return this.names.get(dst) ?? this.names.get(src) ?? '';
  }

  isScert(src: number, dst: number): boolean { return this.scert.has(src) || this.scert.has(dst); }

  /** Every server port. */
  ports(): Set<number> { return new Set(this.names.keys()); }
}

const COLORS = {
  ethernet: '#5b9bd5', arp: '#e6a23c', ip: '#67c23a', icmp: '#909399', tcp: '#e6a23c', udp: '#409eff', data: '#909399',
  dns: '#b5c9e8', dhcp: '#b5c9e8', tls: '#7ec699', scert: '#c792ea', medius: '#ff9580', game: '#f2c55c', scertPayload: '#b5c9e8',
};

// ── Byte helpers ─────────────────────────────────────────────────────────────

const u16be = (b: Uint8Array, o: number) => (o + 1 < b.length ? (b[o] << 8) | b[o + 1] : 0);
const u16le = (b: Uint8Array, o: number) => (o + 1 < b.length ? b[o] | (b[o + 1] << 8) : 0);
const u32be = (b: Uint8Array, o: number) => (o + 3 < b.length ? ((b[o] << 24) | (b[o + 1] << 16) | (b[o + 2] << 8) | b[o + 3]) >>> 0 : 0);
const u32le = (b: Uint8Array, o: number) => (o + 3 < b.length ? (b[o] | (b[o + 1] << 8) | (b[o + 2] << 16) | (b[o + 3] << 24)) >>> 0 : 0);
const hx = (v: number, digits = 2) => v.toString(16).toUpperCase().padStart(digits, '0');
const mac = (b: Uint8Array, o: number) => (o + 6 <= b.length ? Array.from(b.subarray(o, o + 6), x => hx(x)).join(':') : '00:00:00:00:00:00');
const ip4 = (b: Uint8Array, o: number) => (o + 4 <= b.length ? `${b[o]}.${b[o + 1]}.${b[o + 2]}.${b[o + 3]}` : '0.0.0.0');
const latin1 = (b: Uint8Array) => Array.from(b, c => String.fromCharCode(c)).join('');
const cstr = (b: Uint8Array) => { const end = b.indexOf(0); return latin1(end < 0 ? b : b.subarray(0, end)); };

function etherTypeName(t: number): string {
  return t === 0x0800 ? 'IPv4' : t === 0x0806 ? 'ARP' : t === 0x86dd ? 'IPv6' : 'Unknown';
}
function ipProtoName(p: number): string {
  return p === 1 ? 'ICMP' : p === 6 ? 'TCP' : p === 17 ? 'UDP' : 'Unknown';
}
function icmpTypeName(t: number): string {
  return ({ 0: 'Echo Reply', 3: 'Destination Unreachable', 8: 'Echo Request', 11: 'Time Exceeded' } as Record<number, string>)[t] ?? 'Other';
}

// ── Entry point ──────────────────────────────────────────────────────────────

/** The RC4 keys (64 bytes each) the dissection in progress tries on encrypted SCERT records. */
let sessionKeys: Uint8Array[] = [];

/**
 * Decodes one Ethernet frame (from the destination MAC). `keys` are Medius RC4 session keys: an encrypted SCERT
 * record is read with the first whose decryption its hash confirms.
 */
export function dissect(frame: Uint8Array, ports: PortMap = new PortMap(), keys: Uint8Array[] = []): Dissection {
  sessionKeys = keys;
  const layers: Layer[] = [];
  const s: Summary = { protocol: '', server: '', source: '', destination: '', info: '', messages: [], about: '' };
  const done = () => {
    s.about = [...layers].reverse().find(l => l.about)?.about ?? '';
    return { layers, summary: s };
  };
  if (frame.length < 14) {
    s.protocol = '???';
    s.info = 'Frame too short';
    return done();
  }
  const etherType = u16be(frame, 12);
  layers.push({
    label: 'Ethernet II', color: COLORS.ethernet, offset: 0, length: 14,
    fields: [
      { name: 'Destination', value: mac(frame, 0) },
      { name: 'Source', value: mac(frame, 6) },
      { name: 'Type', value: `0x${hx(etherType, 4)} (${etherTypeName(etherType)})` },
    ],
  });
  s.source = mac(frame, 6);
  s.destination = mac(frame, 0);
  if (etherType === 0x0806) {
    arp(frame, 14, layers, s);
  } else if (etherType === 0x0800) {
    ipv4(frame, 14, ports, layers, s);
  } else {
    s.protocol = `ETH(0x${hx(etherType, 4)})`;
    s.info = `EtherType 0x${hx(etherType, 4)} (${etherTypeName(etherType)})`;
  }
  return done();
}

// ── ARP / IPv4 / ICMP / TCP / UDP ────────────────────────────────────────────

function arp(b: Uint8Array, off: number, layers: Layer[], s: Summary): void {
  s.protocol = 'ARP';
  if (b.length < off + 28) { s.info = 'Truncated ARP'; return; }
  const op = u16be(b, off + 6);
  const senderIp = ip4(b, off + 14);
  const targetIp = ip4(b, off + 24);
  s.info = op === 1 ? `Who has ${targetIp}? Tell ${senderIp}` : op === 2 ? `${senderIp} is at ${mac(b, off + 8)}` : `ARP opcode ${op}`;
  layers.push({
    label: 'ARP', color: COLORS.arp, offset: off, length: 28,
    about: op === 1 ? `Asks which network card has ${targetIp}, so frames can be addressed to it.` : op === 2 ? 'Answers an ARP question with this card\'s address.' : undefined,
    fields: [
      { name: 'Opcode', value: op === 1 ? '1 (Request)' : op === 2 ? '2 (Reply)' : String(op) },
      { name: 'Sender MAC', value: mac(b, off + 8) },
      { name: 'Sender IP', value: senderIp },
      { name: 'Target MAC', value: mac(b, off + 18) },
      { name: 'Target IP', value: targetIp },
    ],
  });
}

function ipv4(b: Uint8Array, off: number, ports: PortMap, layers: Layer[], s: Summary): void {
  if (b.length < off + 20) { s.protocol = 'IPv4'; s.info = 'Truncated IPv4 header'; return; }
  const ihl = (b[off] & 0x0f) * 4;
  const totalLen = u16be(b, off + 2);
  const proto = b[off + 9];
  const src = ip4(b, off + 12);
  const dst = ip4(b, off + 16);
  const id = u16be(b, off + 4);
  const flagsFrag = u16be(b, off + 6);
  layers.push({
    label: 'Internet Protocol Version 4', color: COLORS.ip, offset: off, length: ihl,
    fields: [
      { name: 'Version', value: String(b[off] >> 4) },
      { name: 'Header Length', value: `${ihl} bytes` },
      { name: 'Total Length', value: String(totalLen) },
      { name: 'Identification', value: `0x${hx(id, 4)} (${id})` },
      { name: 'Flags', value: `0x${hx((flagsFrag >> 13) & 7, 1)}` },
      { name: 'Fragment Offset', value: String(flagsFrag & 0x1fff) },
      { name: 'TTL', value: String(b[off + 8]) },
      { name: 'Protocol', value: `${proto} (${ipProtoName(proto)})` },
      { name: 'Source Address', value: src },
      { name: 'Destination Address', value: dst },
    ],
  });
  s.source = src;
  s.destination = dst;
  s.protocol = `IP(${proto})`;
  s.info = `${src} → ${dst}  ${ipProtoName(proto)}`;
  const payOff = off + ihl;
  if (proto === 1) {
    s.protocol = 'ICMP';
    if (b.length >= payOff + 8) {
      const type = b[payOff];
      s.info = `${icmpTypeName(type)} (type ${type}, code ${b[payOff + 1]})`;
      layers.push({
        label: 'Internet Control Message Protocol', color: COLORS.icmp, offset: payOff, length: Math.min(8, b.length - payOff),
        about: type === 8 ? 'A ping: is that host there?' : type === 0 ? 'The answer to a ping.' : undefined,
        fields: [
          { name: 'Type', value: `${type} (${icmpTypeName(type)})` },
          { name: 'Code', value: String(b[payOff + 1]) },
          { name: 'Identifier', value: `0x${hx(u16be(b, payOff + 4), 4)}` },
          { name: 'Sequence', value: String(u16be(b, payOff + 6)) },
        ],
      });
    }
  } else if (proto === 6) {
    tcp(b, payOff, totalLen, ihl, src, dst, ports, layers, s);
  } else if (proto === 17) {
    udp(b, payOff, src, dst, ports, layers, s);
  }
}

function tcp(b: Uint8Array, off: number, totalLen: number, ihl: number, srcIp: string, dstIp: string, ports: PortMap, layers: Layer[], s: Summary): void {
  s.protocol = 'TCP';
  if (b.length < off + 20) { s.info = 'Truncated TCP header'; return; }
  const srcPort = u16be(b, off);
  const dstPort = u16be(b, off + 2);
  const dataOff = (b[off + 12] >> 4) * 4;
  const flags = b[off + 13];
  const flagNames = ['FIN', 'SYN', 'RST', 'PSH', 'ACK', 'URG'].filter((_, i) => flags & (1 << i));
  const server = ports.server(srcPort, dstPort);
  const syn = flags & 0x02;
  const about = syn && !(flags & 0x10) ? `Opens a connection${server ? ` to the ${server} server` : ''} (the first step of TCP's three-way handshake).`
    : syn ? 'Accepts the connection (the second step of the handshake).'
      : flags & 0x04 ? 'Resets (abandons) the connection.'
        : flags & 0x01 ? 'Closes this side of the connection.' : undefined;
  layers.push({
    label: server ? `Transmission Control Protocol  [${server} :${Math.max(srcPort, dstPort)}]` : 'Transmission Control Protocol',
    color: COLORS.tcp, offset: off, length: dataOff, about,
    fields: [
      { name: 'Source Port', value: String(srcPort) },
      { name: 'Destination Port', value: String(dstPort) },
      { name: 'Sequence Number', value: String(u32be(b, off + 4)) },
      { name: 'Acknowledgment', value: String(u32be(b, off + 8)) },
      { name: 'Header Length', value: `${dataOff} bytes` },
      { name: 'Flags', value: `0x${hx(flags)} (${flagNames.length ? flagNames.join(', ') : 'none'})` },
      { name: 'Window', value: String(u16be(b, off + 14)) },
    ],
  });
  const payOff = off + dataOff;
  // The IP total length leaves out Ethernet padding.
  const payLen = Math.min(totalLen - ihl - dataOff, b.length - payOff);
  s.server = server;
  s.source = `${srcIp}:${srcPort}`;
  s.destination = `${dstIp}:${dstPort}`;
  s.info = `${srcPort} → ${dstPort} [${flagNames.join(', ')}] Len=${Math.max(payLen, 0)}`;
  if (server === 'DNS') { s.protocol = 'DNS'; }
  if (payLen <= 0) { return; }
  const payload = b.subarray(payOff, payOff + payLen);

  if (server && ports.isScert(srcPort, dstPort)) {
    const records = parseScert(payload, payOff, server === 'DME');
    if (records.length) {
      scertLayers(records, server, layers);
      summarizeScert(records, s);
      return;
    }
  }
  if (server === 'DNAS' || srcPort === 443 || dstPort === 443) {
    if (tls(payload, payOff, layers, s)) { return; }
  }
  if (http(payload, payOff, layers, s)) { return; }
  layers.push({ label: `Data (${payLen} bytes)`, color: COLORS.data, offset: payOff, length: payLen, fields: [{ name: 'Length', value: `${payLen} bytes` }] });
}

function udp(b: Uint8Array, off: number, srcIp: string, dstIp: string, ports: PortMap, layers: Layer[], s: Summary): void {
  s.protocol = 'UDP';
  if (b.length < off + 8) { s.info = 'Truncated UDP header'; return; }
  const srcPort = u16be(b, off);
  const dstPort = u16be(b, off + 2);
  const udpLen = u16be(b, off + 4);
  const server = ports.server(srcPort, dstPort);
  layers.push({
    label: server ? `User Datagram Protocol  [${server}]` : 'User Datagram Protocol', color: COLORS.udp, offset: off, length: 8,
    fields: [
      { name: 'Source Port', value: String(srcPort) },
      { name: 'Destination Port', value: String(dstPort) },
      { name: 'Length', value: String(udpLen) },
    ],
  });
  // The UDP length, not the frame's, bounds the payload (no Ethernet padding).
  const payLen = Math.min(Math.max(udpLen - 8, 0), b.length - off - 8);
  const payOff = off + 8;
  s.server = server;
  s.source = `${srcIp}:${srcPort}`;
  s.destination = `${dstIp}:${dstPort}`;
  s.info = `${srcPort} → ${dstPort} Len=${payLen}`;
  if (payLen <= 0) { return; }
  const payload = b.subarray(payOff, payOff + payLen);

  if ((srcPort === 53 || dstPort === 53 || server === 'DNS') && dns(payload, payOff, layers, s)) { return; }
  if ((srcPort === 67 || srcPort === 68) && (dstPort === 67 || dstPort === 68) && dhcp(payload, payOff, layers, s)) { return; }
  // SCERT over UDP (NAT, the DME's aux channel): only a payload that is whole records.
  if (ports.isScert(srcPort, dstPort)) {
    const records = parseScert(payload, payOff, server === 'DME');
    if (records.length && records.reduce((n, r) => n + r.frameLength, 0) === payLen) {
      scertLayers(records, server, layers);
      summarizeScert(records, s);
      return;
    }
  }
  layers.push({ label: `Data (${payLen} bytes)`, color: COLORS.data, offset: payOff, length: payLen, fields: [{ name: 'Length', value: `${payLen} bytes` }] });
}

// ── DNS / DHCP ───────────────────────────────────────────────────────────────

/** A DNS name at `p` (following compression pointers): the name and where the name ends in place. */
function dnsName(m: Uint8Array, p: number): { name: string; end: number } | null {
  const labels: string[] = [];
  let end = -1;
  for (let hops = 0; hops < 32 && p < m.length; hops++) {
    const n = m[p];
    if (n === 0) { return { name: labels.join('.'), end: end < 0 ? p + 1 : end }; }
    if ((n & 0xc0) === 0xc0) {
      if (p + 1 >= m.length) { return null; }
      if (end < 0) { end = p + 2; }
      p = ((n & 0x3f) << 8) | m[p + 1];
      continue;
    }
    if (p + 1 + n > m.length) { return null; }
    labels.push(latin1(m.subarray(p + 1, p + 1 + n)));
    p += 1 + n;
  }
  return null;
}

const DNS_TYPES: Record<number, string> = { 1: 'A', 5: 'CNAME', 12: 'PTR', 15: 'MX', 16: 'TXT', 28: 'AAAA', 33: 'SRV' };

function dns(m: Uint8Array, base: number, layers: Layer[], s: Summary): boolean {
  if (m.length < 12) { return false; }
  const id = u16be(m, 0);
  const flags = u16be(m, 2);
  const qd = u16be(m, 4);
  const an = u16be(m, 6);
  const response = (flags & 0x8000) !== 0;
  const fields: Field[] = [
    { name: 'Transaction Id', value: `0x${hx(id, 4)}` },
    { name: 'Flags', value: `0x${hx(flags, 4)} (${response ? 'response' : 'query'}, rcode ${flags & 0xf})` },
    { name: 'Questions', value: String(qd) },
    { name: 'Answers', value: String(an) },
  ];
  let p = 12;
  let query = '';
  for (let i = 0; i < qd; i++) {
    const q = dnsName(m, p);
    if (!q || q.end + 4 > m.length) { break; }
    const type = u16be(m, q.end);
    if (!query) { query = q.name; }
    fields.push({ name: 'Query', value: `${q.name} (${DNS_TYPES[type] ?? `type ${type}`})` });
    p = q.end + 4;
  }
  const answers: string[] = [];
  for (let i = 0; i < an; i++) {
    const r = dnsName(m, p);
    if (!r || r.end + 10 > m.length) { break; }
    const type = u16be(m, r.end);
    const len = u16be(m, r.end + 8);
    const data = r.end + 10;
    if (data + len > m.length) { break; }
    const value = type === 1 && len === 4 ? ip4(m, data) : type === 5 ? dnsName(m, data)?.name ?? '?' : `${len} bytes`;
    if (type === 1) { answers.push(value); }
    fields.push({ name: 'Answer', value: `${r.name} ${DNS_TYPES[type] ?? `type ${type}`} ${value} (TTL ${u32be(m, r.end + 4)})` });
    p = data + len;
  }
  const host = query ? hostAbout(query) : undefined;
  layers.push({
    label: `Domain Name System (${response ? 'response' : 'query'})`, color: COLORS.dns, offset: base, length: m.length, fields,
    about: response
      ? `${query ? `${query} is at ${answers.join(', ') || '(no address)'}.` : 'A DNS answer.'}${host ? ` ${host}` : ''}`
      : `Looks up the address of ${query || 'a host'}.${host ? ` ${host}` : ''}`,
  });
  s.protocol = 'DNS';
  s.server = s.server || 'DNS';
  s.info = `${response ? 'Response' : 'Query'} 0x${hx(id, 4)} ${query}${response ? ` (${an} answer${an === 1 ? '' : 's'}${answers.length ? `: ${answers.join(', ')}` : ''})` : ''}`;
  if (query) { s.messages.push(query); }
  return true;
}

function dhcp(m: Uint8Array, base: number, layers: Layer[], s: Summary): boolean {
  if (m.length < 240 || u32be(m, 236) !== 0x63825363) { return false; }
  const fields: Field[] = [
    { name: 'Op', value: m[0] === 1 ? '1 (Request)' : '2 (Reply)' },
    { name: 'Transaction Id', value: `0x${hx(u32be(m, 4), 8)}` },
    { name: 'Client Address', value: ip4(m, 12) },
    { name: 'Your Address', value: ip4(m, 16) },
    { name: 'Client MAC', value: mac(m, 28) },
  ];
  let type = 0;
  for (let p = 240; p < m.length;) {
    const code = m[p];
    if (code === 255) { break; }
    if (code === 0) { p++; continue; }
    const len = m[p + 1] ?? 0;
    const v = m.subarray(p + 2, p + 2 + len);
    if (code === 53) { type = v[0]; }
    else if (code === 50) { fields.push({ name: 'Requested Address', value: ip4(v, 0) }); }
    else if (code === 54) { fields.push({ name: 'Server', value: ip4(v, 0) }); }
    else if (code === 1) { fields.push({ name: 'Subnet Mask', value: ip4(v, 0) }); }
    else if (code === 3) { fields.push({ name: 'Router', value: ip4(v, 0) }); }
    else if (code === 6) { fields.push({ name: 'DNS Servers', value: Array.from({ length: len >> 2 }, (_, i) => ip4(v, i * 4)).join(', ') }); }
    else if (code === 51) { fields.push({ name: 'Lease', value: `${u32be(v, 0)} s` }); }
    else if (code === 12) { fields.push({ name: 'Host Name', value: latin1(v) }); }
    p += 2 + len;
  }
  const t = DHCP_TYPES[type];
  fields.splice(1, 0, { name: 'Message Type', value: t ? `${type} (${t.name})` : String(type) });
  layers.push({ label: `DHCP ${t?.name ?? ''}`.trim(), color: COLORS.dhcp, offset: base, length: m.length, fields, about: t?.about });
  s.protocol = 'DHCP';
  s.server = 'DHCP';
  s.info = `DHCP ${t?.name ?? type}${type === 2 || type === 5 ? ` ${ip4(m, 16)}` : ''}`;
  if (t) { s.messages.push(t.name); }
  return true;
}

// ── DNAS: TLS and HTTP ───────────────────────────────────────────────────────

const CIPHERS: Record<number, string> = {
  0x0004: 'RSA_WITH_RC4_128_MD5', 0x0005: 'RSA_WITH_RC4_128_SHA', 0x0009: 'RSA_WITH_DES_CBC_SHA',
  0x000a: 'RSA_WITH_3DES_EDE_CBC_SHA', 0x002f: 'RSA_WITH_AES_128_CBC_SHA', 0x0035: 'RSA_WITH_AES_256_CBC_SHA',
  0x010080: 'SSL2_RC4_128_WITH_MD5', 0x0700c0: 'SSL2_DES_192_EDE3_CBC_WITH_MD5', 0x060040: 'SSL2_DES_64_CBC_WITH_MD5',
};
const tlsVersion = (major: number, minor: number) =>
  major === 3 ? (minor === 0 ? 'SSL 3.0' : `TLS 1.${minor - 1}`) : major === 0 && minor === 2 ? 'SSL 2.0' : `${major}.${minor}`;

/** The TLS records of the DNAS connection. False when the payload is not TLS. */
function tls(m: Uint8Array, base: number, layers: Layer[], s: Summary): boolean {
  // An SSLv2-format ClientHello: [0x80|len hi][len lo][1][version][cipher specs len][session id len][challenge len]...
  if (m.length >= 11 && m[0] & 0x80 && m[2] === 1) {
    const len = ((m[0] & 0x7f) << 8) | m[1];
    const specLen = u16be(m, 5);
    const specs: string[] = [];
    for (let i = 0; i + 3 <= specLen && 11 + i + 3 <= m.length; i += 3) {
      const c = (m[11 + i] << 16) | (m[12 + i] << 8) | m[13 + i];
      specs.push(CIPHERS[c] ?? `0x${hx(c, 6)}`);
    }
    layers.push({
      label: 'SSLv2 ClientHello', color: COLORS.tls, offset: base, length: Math.min(len + 2, m.length), about: `${SSL2_HELLO_ABOUT} ${TLS_HANDSHAKE[1].about}`,
      fields: [
        { name: 'Length', value: `${len} bytes` },
        { name: 'Version', value: tlsVersion(m[3], m[4]) },
        { name: 'Cipher Suites', value: specs.join(', ') || '(none)' },
      ],
    });
    s.protocol = 'TLS';
    s.info = 'ClientHello (SSLv2 format)';
    s.messages.push('ClientHello');
    return true;
  }
  let p = 0;
  const names: string[] = [];
  while (p + 5 <= m.length) {
    const type = m[p];
    const content = TLS_CONTENT[type];
    if (!content || m[p + 1] !== 3) { break; }
    const len = u16be(m, p + 3);
    const body = m.subarray(p + 5, Math.min(p + 5 + len, m.length));
    const fields: Field[] = [
      { name: 'Content Type', value: `${type} (${content.name})` },
      { name: 'Version', value: tlsVersion(m[p + 1], m[p + 2]) },
      { name: 'Length', value: `${len} bytes${body.length < len ? ` (${body.length} in this segment)` : ''}` },
    ];
    let label = content.name;
    let about = content.about;
    if (type === 22) {
      // Handshake messages in the clear: [type][length:u24]. After ChangeCipherSpec they are encrypted (Finished).
      const hs = TLS_HANDSHAKE[body[0]];
      const hsLen = (body[1] << 16) | (body[2] << 8) | body[3];
      if (hs && body.length >= 4 && hsLen + 4 <= len) {
        label = hs.name;
        about = hs.about;
        fields.push({ name: 'Handshake Type', value: `${body[0]} (${hs.name})` });
        if ((body[0] === 1 || body[0] === 2) && body.length >= 39) {
          fields.push({ name: 'Hello Version', value: tlsVersion(body[4], body[5]) });
          const sid = body[38];
          if (body[0] === 2 && body.length >= 39 + sid + 2) {
            const c = u16be(body, 39 + sid);
            fields.push({ name: 'Cipher Suite', value: `0x${hx(c, 4)} (${CIPHERS[c] ?? 'unknown'})` });
          }
        }
      } else {
        label = 'Encrypted Handshake (Finished)';
        about = TLS_HANDSHAKE[20].about;
      }
    }
    names.push(label);
    layers.push({ label: `TLS  ${label}`, color: COLORS.tls, offset: base + p, length: Math.min(5 + len, m.length - p), fields, about });
    p += 5 + len;
  }
  if (!names.length) { return false; }
  layers.splice(layers.length - names.length, 0, {
    label: 'Transport Layer Security (DNAS)', color: COLORS.tls, offset: base, length: m.length, about: TLS_ABOUT,
    fields: [{ name: 'Records', value: String(names.length) }],
  });
  s.protocol = 'TLS';
  s.messages.push(...names);
  s.info = names.join(', ');
  return true;
}

/** Plain HTTP (a patch or news server, or DNAS run without TLS). */
function http(m: Uint8Array, base: number, layers: Layer[], s: Summary): boolean {
  const head = latin1(m.subarray(0, Math.min(m.length, 512)));
  const first = head.split('\r\n')[0];
  if (!/^(GET|POST|HEAD|PUT) \S+ HTTP\/1\.[01]$|^HTTP\/1\.[01] \d{3}/.test(first)) { return false; }
  const headerEnd = head.indexOf('\r\n\r\n');
  const fields = head.slice(0, headerEnd < 0 ? head.length : headerEnd).split('\r\n').map((line, i) => {
    const colon = line.indexOf(':');
    return i === 0 || colon < 0 ? { name: i === 0 ? 'Line' : 'Header', value: line } : { name: line.slice(0, colon), value: line.slice(colon + 1).trim() };
  });
  const request = !first.startsWith('HTTP/');
  layers.push({
    label: `Hypertext Transfer Protocol (${request ? 'request' : 'response'})`, color: COLORS.dns, offset: base, length: m.length, fields,
    about: request ? 'An HTTP request.' : 'An HTTP reply.',
  });
  s.protocol = 'HTTP';
  s.info = first;
  return true;
}

// ── SCERT ────────────────────────────────────────────────────────────────────

/** RT_MSG types whose payload is an app message on a lobby connection. */
const APP_TYPES = new Set([0x0a, 0x0b, 0x3b, 0x3c]);
/** On a game (DME) connection, the peer relay records carry app messages too. */
const DME_APP_TYPES = new Set([...APP_TYPES, 0x02, 0x03, 0x04, 0x32, 0x33, 0x34, 0x0c]);

export function isAppRecord(type: number, dme: boolean): boolean {
  return (dme ? DME_APP_TYPES : APP_TYPES).has(type);
}

/** Bytes before the app payload: APP_SINGLE's u16 target and APP_LIST's [count][u16 x count]. */
function appPrefix(type: number, payload: Uint8Array): number {
  if (type === 0x03 || type === 0x33) { return 2; }
  if (type === 0x04 || type === 0x34) { return payload.length ? 1 + payload[0] * 2 : 1; }
  return 0;
}

export interface MediusMessage {
  cls: number;
  className: string;
  type: number;
  typeName: string;
  frameOffset: number;
  fields: Field[];
}

export interface DmeMessage {
  cls: number;
  id: number;
  name: string;
  display: string;
  fields: Field[];
  frameOffset: number;
  length: number;
  game: boolean;
  description?: string;
}

export interface ScertRecord {
  type: number;
  typeName: string;
  encrypted: boolean;
  payloadLength: number;
  hash?: number;
  /** Which session key decrypted it (an index into the keys given), when one did. */
  decryptedWith?: number;
  medius?: MediusMessage;
  dme?: DmeMessage[];
  payloadFields?: Field[];
  frameOffset: number;
  frameLength: number;
}

/** The SCERT records in a TCP or UDP payload; stops at the first that is not whole or not a known type. */
export function parseScert(payload: Uint8Array, frameBase = 0, dmeConnection = false, keys: Uint8Array[] = sessionKeys): ScertRecord[] {
  const out: ScertRecord[] = [];
  let off = 0;
  while (off + 3 <= payload.length) {
    const raw = payload[off];
    const encrypted = (raw & 0x80) !== 0;
    const type = raw & 0x7f;
    if (!(type in RT_MSG_TYPE)) { break; }
    const len = u16le(payload, off + 1);
    const hdr = encrypted ? 7 : 3;
    const total = hdr + len;
    if (off + total > payload.length) { break; }
    const record: ScertRecord = {
      type, typeName: RT_MSG_TYPE[type], encrypted, payloadLength: len, frameOffset: frameBase + off, frameLength: total,
      hash: encrypted ? u32be(payload, off + 3) : undefined,
    };
    let body = payload.subarray(off + hdr, off + total);
    if (encrypted && len > 0) {
      const hash = payload.subarray(off + 3, off + 7);
      for (let k = 0; k < keys.length; k++) {
        const plain = decrypt(keys[k], hash, body);
        if (hashMatches(plain, hash)) { body = plain; record.decryptedWith = k; break; }
      }
    }
    const readable = !encrypted || record.decryptedWith !== undefined;
    const app = isAppRecord(type, dmeConnection);
    if (app && dmeConnection) {
      // Ciphertext never parses to its end, so encrypted records stay unlabelled.
      const prefix = appPrefix(type, body);
      if (prefix < len) { record.dme = parseDmeApp(body.subarray(prefix), frameBase + off + hdr + prefix) ?? undefined; }
    } else if (app && len >= 2) {
      const cls = body[0];
      const mType = body[1];
      // An encrypted record's class and type bytes are ciphertext: only believe a plausible pair.
      if (readable || plausibleMedius(cls, mType)) {
        const schema = MEDIUS_SCHEMAS[(mType << 8) | cls];
        record.medius = {
          cls, className: className(cls), type: mType, typeName: mediusTypeName(cls, mType), frameOffset: frameBase + off + hdr,
          fields: schema ? payloadFields(schema, body.subarray(2)) : [],
        };
      }
    } else if (!app && len > 0 && readable && SCERT_SCHEMAS[type]) {
      record.payloadFields = payloadFields(SCERT_SCHEMAS[type], body);
    }
    out.push(record);
    off += total;
  }
  return out;
}

/** PS2-era names for Lobby ids newer Medius reused (TicketLogin, not InvitePlayerToClan). */
const PS2_LOBBY: Record<number, string> = { 0x62: 'TicketLogin', 0x63: 'TicketLoginResponse', 0x64: 'GetUniverse', 0x65: 'GetUniverseResponse' };

function classTable(cls: number): Record<number, string> | null {
  return cls === 0 || cls === 3 ? MediusDmeMessageIds : cls === 1 || cls === 2 || cls === 5 ? MediusLobbyMessageId : cls === 4 ? MediusLobbyExtMessageId : null;
}

function plausibleMedius(cls: number, type: number): boolean {
  const table = classTable(cls);
  if (!table) { return false; }
  return (cls === 1 || cls === 2 || cls === 5) && type in PS2_LOBBY ? true : type in table;
}

export function mediusTypeName(cls: number, type: number): string {
  if ((cls === 1 || cls === 2 || cls === 5) && PS2_LOBBY[type]) { return PS2_LOBBY[type]; }
  const name = classTable(cls)?.[type];
  if (name) { return name; }
  return PS2_LOBBY[type] ?? MediusLobbyMessageId[type] ?? MediusLobbyExtMessageId[type] ?? MediusDmeMessageIds[type] ?? `0x${hx(type)}`;
}

export function className(cls: number): string {
  const name = NetMessageClass[cls];
  return name ? name.replace(/^MessageClass/, '') : `0x${hx(cls)}`;
}

/** A Medius or SCERT payload read against its layout. */
export function payloadFields(schema: PayloadField[], payload: Uint8Array): Field[] {
  const fields: Field[] = [];
  let off = 0;
  for (const f of schema) {
    if (off >= payload.length) {
      if (!f.optional) { break; }
      continue;
    }
    const avail = Math.min(f.length, payload.length - off);
    const bytes = payload.subarray(off, off + avail);
    let value: string;
    if (f.type === 'uint' || f.type === 'bool') {
      let v = 0;
      for (let i = 0; i < avail; i++) { v += bytes[i] * 2 ** (8 * i); }
      if (f.type === 'bool') {
        value = v !== 0 ? 'true' : 'false';
      } else {
        const name = f.enum ? ENUMS[f.enum]?.[v] : undefined;
        // Status codes are signed: show MediusLoginFailed's -995, not 4294966301.
        const shown = name && avail === 4 && v > 0x7fffffff ? v - 2 ** 32 : v;
        value = name ? `${shown} (${name})` : `${v} (0x${v.toString(16).toUpperCase()})`;
      }
    } else if (f.type === 'asciiz') {
      value = cstr(bytes) || '(empty)';
    } else {
      const printable = bytes.length > 0 && bytes.every(c => c === 0 || (c >= 0x20 && c < 0x7f));
      value = Array.from(bytes, c => hx(c)).join(' ') + (printable ? `  "${latin1(bytes.filter(c => c !== 0))}"` : '');
    }
    fields.push({ name: f.name, value });
    off += f.length;
  }
  return fields;
}

// ── DME ──────────────────────────────────────────────────────────────────────

const gameMessages = new Map<number, GameMessage>(GAME_MESSAGES.map(m => [m.id, m]));
const objectClasses = new Map<number, ObjectClass>(OBJECT_CLASSES.map(c => [c.type, c]));
const recordSize = (c: ObjectClass) => c.fields.reduce((n, f) => n + f.size, 0);

const TYPE_WIDTH: Record<string, number> = { u8: 1, s8: 1, u16: 2, s16: 2, u32: 4, s32: 4, f32: 4, vec3: 12 };
function typeWidth(type: string): number {
  return TYPE_WIDTH[type] ?? (type.startsWith('str:') ? Number(type.slice(4)) : 0);
}

const f32 = (b: Uint8Array, o: number) => new DataView(b.buffer, b.byteOffset + o, 4).getFloat32(0, true);
const num = (v: number) => (Number.isInteger(v) ? String(v) : String(Math.round(v * 100) / 100));

/** A game field's value as dme_objects.py shows it. */
export function decodeValue(type: string, d: Uint8Array): string {
  if (type.startsWith('str:') || type === 'cstr') { return `"${cstr(d)}"`; }
  if (type === 'hex') { return Array.from(d, c => hx(c)).join(''); }
  if (d.length < typeWidth(type)) { return '?'; }
  switch (type) {
    case 'u8': return String(d[0]);
    case 's8': return String((d[0] << 24) >> 24);
    case 'u16': return String(u16le(d, 0));
    case 's16': return String((u16le(d, 0) << 16) >> 16);
    case 'u32': { const v = u32le(d, 0); return v > 0xffff ? `0x${hx(v, 8)}` : String(v); }
    case 's32': return String(u32le(d, 0) | 0);
    case 'f32': return num(f32(d, 0));
    case 'vec3': return `(${num(f32(d, 0))}, ${num(f32(d, 4))}, ${num(f32(d, 8))})`;
    default: return Array.from(d, c => hx(c)).join('');
  }
}

/**
 * One DME app payload split into its messages, as dme_objects.split does: object update, create and destroy,
 * end of batch, ping, server version, and the game's messages. Null when it does not parse to its end
 * (ciphertext, unknown ids).
 */
export function parseDmeApp(app: Uint8Array, frameBase = 0): DmeMessage[] | null {
  const msgs: DmeMessage[] = [];
  let p = 0;
  while (p < app.length) {
    if (p + 2 > app.length) { return null; }
    const cls = app[p];
    const id = app[p + 1];
    const msg: DmeMessage = { cls, id, name: '', display: '', fields: [], frameOffset: frameBase + p, length: 0, game: false };
    let len: number;
    if (cls === 0) {
      const name = DmeAppMessageId[id];
      if (!name) { return null; }
      if (id === 0x00) {
        len = Math.min(app.length - p, 2 + 16);
        const text = cstr(app.subarray(p + 2, p + len));
        msg.fields.push({ name: 'Version', value: text });
        msg.display = `ServerVersion "${text}"`;
      } else if (id === 0x01) {
        len = Math.min(app.length - p, 2 + 8);
        const b = app.subarray(p + 2, p + len);
        if (b.length >= 4) { msg.fields.push({ name: 'Time Of Send', value: String(u32le(b, 0)) }); }
        if (b.length >= 5) { msg.fields.push({ name: 'Ping Instance', value: String(b[4]) }); }
        if (b.length >= 6) { msg.fields.push({ name: 'Request Echo', value: b[5] ? 'true' : 'false' }); }
        msg.display = b.length >= 6 && b[5] === 0 ? 'Ping (echo)' : 'Ping';
      } else if (id === 0x03) {
        if (p + 6 > app.length) { return null; }
        const type = app[p + 2];
        const n = app[p + 3];
        const objId = u16le(app, p + 4);
        const c = objectClasses.get(type);
        if (!c) { return null; }
        msg.fields.push({ name: 'Class', value: `${type} (${c.name})` }, { name: 'Object Id', value: `0x${hx(objId)} (${objId})` });
        let q = p + 6;
        for (let i = 0; i < n; i++) {
          if (q >= app.length || app[q] >= c.fields.length) { return null; }
          const f = c.fields[app[q]];
          if (q + 1 + f.size > app.length) { return null; }
          msg.fields.push({ name: f.name, value: decodeValue(f.type, app.subarray(q + 1, q + 1 + f.size)) });
          q += 1 + f.size;
        }
        len = q - p;
        msg.display = `ObjectUpdate ${c.name} #${objId}`;
      } else if (id === 0x04) {
        if (p + 38 > app.length) { return null; }
        const owner = app[p + 2];
        const type = app[p + 3];
        const objId = u32le(app, p + 10) & 0xffff;
        const objName = cstr(app.subarray(p + 22, p + 38));
        const c = objectClasses.get(type);
        if (!c || p + 38 + recordSize(c) > app.length) { return null; }
        msg.fields.push(
          { name: 'Owner', value: String(owner) },
          { name: 'Class', value: `${type} (${c.name})` },
          { name: 'Object Id', value: `0x${hx(objId)} (${objId})` },
          { name: 'Stamp', value: `0x${hx(u32le(app, p + 14), 8)}` },
          { name: 'Object Name', value: objName },
        );
        let q = p + 38;
        for (const f of c.fields) {
          msg.fields.push({ name: f.name, value: decodeValue(f.type, app.subarray(q, q + f.size)) });
          q += f.size;
        }
        len = q - p;
        msg.display = `ObjectCreate ${objName} #${objId}`;
      } else if (id === 0x0a) {
        if (p + 4 > app.length) { return null; }
        const objId = u16le(app, p + 2);
        msg.fields.push({ name: 'Object Id', value: `0x${hx(objId)} (${objId})` });
        len = 4;
        msg.display = `ObjectDestroy #${objId}`;
      } else if (id === 0x05) {
        len = 2;
      } else {
        return null;
      }
      msg.name = name;
    } else if (cls === 2 && gameMessages.has(id)) {
      const def = gameMessages.get(id)!;
      const size = def.size ?? app.length - p - 2;
      if (p + 2 + size > app.length) { return null; }
      const data = app.subarray(p + 2, p + 2 + size);
      for (const f of def.fields) {
        const w = typeWidth(f.type);
        if (f.offset > data.length || (w > 0 && f.offset + w > data.length)) { continue; }
        msg.fields.push({ name: f.name, value: decodeValue(f.type, w > 0 ? data.subarray(f.offset, f.offset + w) : data.subarray(f.offset)) });
      }
      len = 2 + size;
      msg.name = def.name;
      msg.game = true;
      msg.description = def.description;
    } else {
      return null;
    }
    if (!msg.display) { msg.display = msg.name; }
    msg.length = len;
    msgs.push(msg);
    p += len;
  }
  return msgs.length ? msgs : null;
}

// ── SCERT layers and summary ─────────────────────────────────────────────────

function recordDisplay(r: ScertRecord): string {
  if (r.medius) { return `${r.typeName}(${r.medius.typeName})`; }
  if (r.dme) { return `${r.typeName}(${[...new Set(r.dme.map(d => d.name))].join(', ')})`; }
  return r.encrypted && r.decryptedWith === undefined ? `${r.typeName} (encrypted)` : r.typeName;
}

function scertLayers(records: ScertRecord[], server: string, layers: Layer[]): void {
  const phase = phaseAbout(server);
  for (const r of records) {
    const hdr = r.encrypted ? 7 : 3;
    const display = recordDisplay(r);
    const recordAbout = scertAbout(r.typeName);
    const encryptedNote = r.encrypted && r.decryptedWith === undefined
      ? ' Its payload is RC4-encrypted with the key from SERVER_CRYPTKEY_PEER; add that key under Session Keys to read it.' : '';
    layers.push({
      label: `SCERT [${server}]  ${display}`, color: COLORS.scert, offset: r.frameOffset, length: hdr,
      about: recordAbout ? `${recordAbout}${encryptedNote}` : encryptedNote.trim() || SCERT_ABOUT,
      fields: [
        { name: 'Server', value: phase ? `${server} (${phase.name})` : server },
        { name: 'Message Type', value: `0x${hx(r.type)} — ${display}` },
        { name: 'Encrypted', value: !r.encrypted ? 'No' : `Yes (hash: 0x${hx(r.hash ?? 0, 8)})${r.decryptedWith !== undefined ? `, decrypted with session key ${r.decryptedWith + 1}` : ''}` },
        { name: 'Payload Length', value: `${r.payloadLength} bytes` },
      ],
    });
    if (r.dme) {
      for (const d of r.dme) {
        layers.push({
          label: d.game ? `Game [SOCOM II]  ${d.display}` : `DME  ${d.display}`,
          color: d.game ? COLORS.game : COLORS.medius, offset: d.frameOffset, length: d.length,
          about: d.game ? d.description || undefined : DME_ABOUT[d.name],
          fields: [
            { name: 'Message Class', value: `0x${hx(d.cls)} — ${className(d.cls)}` },
            { name: 'Message Id', value: `0x${hx(d.id)} — ${d.name}` },
            { name: 'Length', value: `${d.length} bytes` },
            ...d.fields,
          ],
        });
      }
    } else if (r.medius) {
      const m = r.medius;
      const payLen = r.payloadLength - 2;
      layers.push({
        label: `Medius [${m.className}]  ${m.typeName}`, color: COLORS.medius, offset: m.frameOffset, length: 2,
        about: mediusAbout(m.typeName) ?? CLASS_ABOUT[m.className],
        fields: [
          { name: 'Message Class', value: `0x${hx(m.cls)} — ${m.className}` },
          { name: 'Message Type', value: `0x${hx(m.type)} — ${m.typeName}` },
          { name: 'Payload Length', value: `${payLen} bytes` },
          ...m.fields,
        ],
      });
      if (!m.fields.length && payLen > 0) {
        layers.push({ label: `Medius Payload (${payLen} bytes)`, color: COLORS.data, offset: m.frameOffset + 2, length: payLen, fields: [{ name: 'Length', value: `${payLen} bytes` }] });
      }
    } else if (r.payloadFields?.length) {
      layers.push({
        label: `SCERT Payload — ${r.typeName}`, color: COLORS.scertPayload, offset: r.frameOffset + hdr, length: r.payloadLength,
        fields: [{ name: 'Length', value: `${r.payloadLength} bytes` }, ...r.payloadFields],
      });
    } else if (r.payloadLength > 0) {
      layers.push({
        label: `SCERT Payload (${r.payloadLength} bytes)`, color: COLORS.data, offset: r.frameOffset + hdr, length: r.payloadLength,
        fields: [{ name: 'Length', value: `${r.payloadLength} bytes` }],
      });
    }
  }
}

function summarizeScert(records: ScertRecord[], s: Summary): void {
  let proto = 'SCERT';
  for (const r of records) {
    if (r.dme) {
      s.messages.push(...r.dme.map(d => d.display));
      proto = r.dme.some(d => d.game) ? 'Game' : proto === 'Game' ? proto : 'DME';
    } else if (r.medius) {
      s.messages.push(r.medius.typeName);
      if (proto === 'SCERT') { proto = 'Medius'; }
    } else {
      s.messages.push(r.encrypted && r.decryptedWith === undefined && isAppRecord(r.type, true) ? `${r.typeName} (encrypted)` : r.typeName);
    }
  }
  s.protocol = proto;
  const shown = 4;
  s.info = s.messages.slice(0, shown).join(', ') + (s.messages.length > shown ? ` (+${s.messages.length - shown} more)` : '');
}

/** Keep-alives and bare TCP ACKs, which "Hide noise" leaves out. */
export function isNoise(info: string): boolean {
  return /^(\d+ → \d+ \[[A-Z, ]*\] Len=0|((RT_MSG_(CLIENT|SERVER)_ECHO|Ping( \(echo\))?|EndOfBatch)(, )?)+)$/.test(info);
}
