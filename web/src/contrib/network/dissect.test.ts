import { describe, expect, it } from 'vitest';
import { dissect, isNoise, parseDmeApp, PortMap } from './dissect';
import { mediusAbout } from './explain';
import { readPcap, writePcap } from './pcap';

const PS2 = [192, 168, 1, 10];
const SERVER = [10, 0, 0, 2];

const ascii = (text: string, length: number) => { const b = new Uint8Array(length); for (let i = 0; i < text.length; i++) { b[i] = text.charCodeAt(i); } return b; };
const le16 = (v: number) => [v & 0xff, v >> 8];
const le32 = (v: number) => [v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, (v >>> 24) & 0xff];
const be16 = (v: number) => [v >> 8, v & 0xff];

/** An Ethernet + IPv4 frame around a TCP (6) or UDP (17) segment. */
function frame(proto: 6 | 17, src: number[], dst: number[], srcPort: number, dstPort: number, payload: number[] | Uint8Array, tcpFlags = 0x18): Uint8Array {
  const l4 = proto === 6
    ? [...be16(srcPort), ...be16(dstPort), 0, 0, 0, 1, 0, 0, 0, 0, 0x50, tcpFlags, 0x10, 0, 0, 0, 0, 0]
    : [...be16(srcPort), ...be16(dstPort), ...be16(8 + payload.length), 0, 0];
  const total = 20 + l4.length + payload.length;
  const ip = [0x45, 0, ...be16(total), 0, 1, 0, 0, 64, proto, 0, 0, ...src, ...dst];
  return Uint8Array.from([0, 1, 2, 3, 4, 5, 0x00, 0x04, 0x1f, 0xaa, 0xbb, 0xcc, 0x08, 0x00, ...ip, ...l4, ...payload]);
}

/** A plaintext SCERT record. */
const scert = (type: number, body: number[] | Uint8Array) => [type, ...le16(body.length), ...body];

const labels = (f: Uint8Array, ports?: PortMap) => dissect(f, ports).layers.map(l => l.label);

describe('the dissector', () => {
  it('reads a Medius AccountLogin to the authentication server, and says what it is for', () => {
    const body = [0x01, 0x07, ...ascii('1', 21), ...ascii('SESSIONKEY', 17), ...ascii('Seal', 32), ...ascii('secret', 32)];
    const d = dissect(frame(6, PS2, SERVER, 50000, 10078, scert(0x0b, body)));
    expect(d.layers.map(l => l.label)).toEqual([
      'Ethernet II', 'Internet Protocol Version 4', 'Transmission Control Protocol  [MAS :50000]',
      'SCERT [MAS]  RT_MSG_CLIENT_APP_TOSERVER(AccountLogin)', 'Medius [Lobby]  AccountLogin',
    ]);
    const medius = d.layers[4];
    expect(medius.fields).toContainEqual({ name: 'Account Name', value: 'Seal' });
    expect(medius.fields).toContainEqual({ name: 'Password', value: 'secret' });
    expect(medius.about).toMatch(/Logs an account in/);
    expect(d.summary).toMatchObject({ protocol: 'Medius', server: 'MAS', info: 'AccountLogin', source: '192.168.1.10:50000' });
    expect(d.summary.about).toBe(medius.about);
  });

  it('names the game and shows status codes as signed numbers', () => {
    const connect = [...le32(1), ...le32(20034), ...new Array(64).fill(0)];
    const d = dissect(frame(6, PS2, SERVER, 50000, 10071, scert(0x00, connect)));
    const payload = d.layers.find(l => l.label.startsWith('SCERT Payload'))!;
    expect(payload.fields).toContainEqual({ name: 'App Id', value: '20034 (Socom 2 US Navy Seals)' });
    expect(d.layers.find(l => l.label.startsWith('SCERT'))!.about).toMatch(/opens its session/);

    const reply = [0x01, 0x08, ...ascii('1', 21), 0, 0, 0, ...le32(-995), ...le32(7)];
    const r = dissect(frame(6, SERVER, PS2, 10078, 50000, scert(0x0a, reply)));
    expect(r.layers.at(-1)!.fields).toContainEqual({ name: 'Callback Status', value: '-995 (MediusLoginFailed)' });
    expect(r.summary.server).toBe('MAS');
  });

  it('uses the PS2-era names for the reused lobby ids', () => {
    const d = dissect(frame(6, PS2, SERVER, 50000, 10071, scert(0x0b, [0x01, 0x64, ...ascii('1', 21)])));
    expect(d.summary.info).toBe('GetUniverse');
  });

  it('leaves encrypted records unlabelled and says why', () => {
    // [type|0x80][len][hash:4][ciphertext]: 0xFF 0xEE is no Medius class and type.
    const rec = [0x8b, ...le16(4), 1, 2, 3, 4, 0xff, 0xee, 0x12, 0x34];
    const d = dissect(frame(6, PS2, SERVER, 50000, 10075, rec));
    expect(d.layers[3].label).toBe('SCERT [MLS]  RT_MSG_CLIENT_APP_TOSERVER (encrypted)');
    expect(d.layers[3].about).toMatch(/RC4-encrypted/);
    expect(d.summary.info).toBe('RT_MSG_CLIENT_APP_TOSERVER (encrypted)');
  });

  it('reads several records in one segment, and stops at a partial one', () => {
    const payload = [...scert(0x05, []), ...scert(0x1f, []), 0x0b, 0x40, 0x00, 1, 2];
    const d = dissect(frame(6, PS2, SERVER, 50000, 10075, payload));
    expect(d.summary.messages).toEqual(['RT_MSG_CLIENT_ECHO', 'RT_MSG_SERVER_ECHO']);
    expect(isNoise(d.summary.info)).toBe(true);
  });

  it('splits DME app payloads: object messages, pings and SOCOM II game messages', () => {
    const app = [0x00, 0x0a, ...le16(0x21), 0x00, 0x01, ...le32(1234), 7, 0, 0, 0, 0x00, 0x05];
    const msgs = parseDmeApp(Uint8Array.from(app))!;
    expect(msgs.map(m => m.display)).toEqual(['ObjectDestroy #33', 'Ping (echo)', 'EndOfBatch']);
    expect(parseDmeApp(Uint8Array.from([0x00, 0x77]))).toBeNull();

    // APP_SINGLE to the server's relay: a u16 target, then the payload.
    const d = dissect(frame(6, PS2, SERVER, 50000, 10070, scert(0x03, [...le16(1), ...app])));
    expect(d.summary.protocol).toBe('DME');
    expect(d.layers.filter(l => l.label.startsWith('DME')).map(l => l.about)).toEqual([
      expect.stringMatching(/game object is gone/), expect.stringMatching(/round trip/), expect.stringMatching(/batch/),
    ]);
  });

  it('explains DNS lookups of the DNAS gateway, with the answer', () => {
    const name = [5, ...'gate1'.split('').map(c => c.charCodeAt(0)), 2, 117, 115, 4, 100, 110, 97, 115, 11,
      ...'playstation'.split('').map(c => c.charCodeAt(0)), 3, 111, 114, 103, 0];
    const query = [0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, ...name, 0, 1, 0, 1];
    const q = dissect(frame(17, PS2, SERVER, 40000, 53, query));
    expect(q.summary).toMatchObject({ protocol: 'DNS', info: 'Query 0x1234 gate1.us.dnas.playstation.org' });
    expect(q.summary.about).toMatch(/DNAS gateway/);

    const answer = [0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0, ...name, 0, 1, 0, 1, 0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 10, 0, 0, 9];
    const a = dissect(frame(17, SERVER, PS2, 53, 40000, answer));
    expect(a.summary.info).toBe('Response 0x1234 gate1.us.dnas.playstation.org (1 answer: 10.0.0.9)');
    expect(a.summary.about).toMatch(/is at 10\.0\.0\.9/);
  });

  it('follows the DNAS TLS handshake', () => {
    // SSLv2-format ClientHello offering 3DES.
    const v2 = [0x80, 0x1c, 0x01, 0x03, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x10, 0x07, 0x00, 0xc0, ...new Array(16).fill(0xaa)];
    const hello = dissect(frame(6, PS2, SERVER, 50001, 443, v2));
    expect(hello.layers.at(-1)!.label).toBe('SSLv2 ClientHello');
    expect(hello.layers.at(-1)!.fields).toContainEqual({ name: 'Cipher Suites', value: 'SSL2_DES_192_EDE3_CBC_WITH_MD5' });
    expect(hello.summary).toMatchObject({ server: 'DNAS', protocol: 'TLS' });

    // ServerHello (TLS 1.0, RSA_WITH_3DES_EDE_CBC_SHA) and ServerHelloDone in one segment.
    const serverHello = [0x02, 0, 0, 38, 0x03, 0x01, ...new Array(32).fill(1), 0, 0x00, 0x0a, 0x00];
    const done = [0x0e, 0, 0, 0];
    const records = [0x16, 0x03, 0x01, ...be16(serverHello.length), ...serverHello, 0x16, 0x03, 0x01, ...be16(4), ...done];
    const d = dissect(frame(6, SERVER, PS2, 443, 50001, records));
    expect(d.summary.info).toBe('ServerHello, ServerHelloDone');
    expect(d.layers.find(l => l.label === 'TLS  ServerHello')!.fields).toContainEqual({ name: 'Cipher Suite', value: '0x000A (RSA_WITH_3DES_EDE_CBC_SHA)' });

    const data = dissect(frame(6, PS2, SERVER, 50001, 443, [0x17, 0x03, 0x01, 0x00, 0x04, 1, 2, 3, 4]));
    expect(data.summary.about).toMatch(/DNAS message/);
  });

  it('reads ARP, and follows custom server ports', () => {
    const arp = Uint8Array.from([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 4, 0x1f, 0xaa, 0xbb, 0xcc, 0x08, 0x06,
      0, 1, 8, 0, 6, 4, 0, 1, 0, 4, 0x1f, 0xaa, 0xbb, 0xcc, ...PS2, 0, 0, 0, 0, 0, 0, ...SERVER]);
    expect(dissect(arp).summary.info).toBe('Who has 10.0.0.2? Tell 192.168.1.10');

    const f = frame(6, PS2, SERVER, 50000, 10077, scert(0x05, []));
    expect(labels(f).at(-1)).toBe('Data (3 bytes)');
    const ports = new PortMap([{ port: 10077, name: 'MAS', scert: true }]);
    expect(labels(f, ports).at(-1)).toBe('SCERT [MAS]  RT_MSG_CLIENT_ECHO');
  });

  it('explains responses through their request', () => {
    expect(mediusAbout('JoinGameResponse')).toMatch(/DME server/);
    expect(mediusAbout('GetClanByIDResponse')).toMatch(/answer to GetClanByID/);
    expect(mediusAbout('CreateGameRequest0')).toMatch(/Creates a game/);
  });
});

describe('pcap files', () => {
  it('keep each frame and its direction', () => {
    const a = frame(6, PS2, SERVER, 50000, 10078, scert(0x05, []));
    const b = frame(6, SERVER, PS2, 10078, 50000, scert(0x1f, []));
    const back = readPcap(writePcap([
      { direction: 'tx', timestampUs: 1_700_000_000_123_456, data: a },
      { direction: 'rx', timestampUs: 1_700_000_001_000_000, data: b },
    ]), new Set());
    expect(back.map(f => f.direction)).toEqual(['tx', 'rx']);
    expect(back[0].timestampUs).toBe(1_700_000_000_123_456);
    // The destination MAC is not kept; everything after it is.
    expect(back[1].data.subarray(6)).toEqual(b.subarray(6));
  });

  it('work out directions in Ethernet captures from the server ports', () => {
    const a = frame(6, PS2, SERVER, 50000, 10078, scert(0x05, []));
    const b = frame(6, SERVER, PS2, 10078, 50000, scert(0x1f, []));
    const file = new Uint8Array(24 + 2 * 16 + a.length + b.length);
    const v = new DataView(file.buffer);
    v.setUint32(0, 0xa1b2c3d4, true);
    v.setUint32(20, 1, true);
    let off = 24;
    for (const f of [a, b]) {
      v.setUint32(off + 8, f.length, true);
      v.setUint32(off + 12, f.length, true);
      file.set(f, off + 16);
      off += 16 + f.length;
    }
    const frames = readPcap(file, new Set([10078]));
    expect(frames.map(f => f.direction)).toEqual(['tx', 'rx']);
    expect(frames[1].data).toEqual(b);
    expect(() => readPcap(new Uint8Array(30), new Set())).toThrow(/not a \.pcap/);
  });
});
