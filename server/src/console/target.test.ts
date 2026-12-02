import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import grpc from '@grpc/grpc-js';
import protoLoader from '@grpc/proto-loader';
import { decimalMapKeys, describeError, launchArgs, readPort, statusCode, target, writeLaunchFiles } from './target.ts';

test('launch arguments get the port file', () => {
  assert.deepEqual(launchArgs(['bios', 'b.bin', '--port-file', '${portFile}', 'x${portFile}y'], 'C:\\t\\p.json'),
    ['bios', 'b.bin', '--port-file', 'C:\\t\\p.json', 'xC:\\t\\p.jsony']);
});

test('launch files are written and named in the arguments', () => {
  const paths = writeLaunchFiles({ ps2Online: '{"universeName":"Test"}' }, `cds-test-${process.pid}`);
  assert.equal(readFileSync(paths.ps2Online, 'utf8'), '{"universeName":"Test"}');
  assert.deepEqual(launchArgs(['--online-settings', '${file:ps2Online}', '${file:other}'], 'p.json', paths),
    ['--online-settings', paths.ps2Online, '${file:other}'], 'an unknown file is left as it is');
  rmSync(paths.ps2Online);
});

test('the port is read once the port file is complete', () => {
  const dir = mkdtempSync(join(tmpdir(), 'cds-port-'));
  const file = join(dir, 'p.json');
  assert.equal(readPort(file), null);
  writeFileSync(file, '{"port": 281');
  assert.equal(readPort(file), null, 'half-written');
  writeFileSync(file, '{"port":28100,"pid":1}');
  assert.equal(readPort(file), 28100);
  writeFileSync(file, '{"port":0}');
  assert.equal(readPort(file), null);
});

/** A CDP server with just enough to be attached to and described. */
function fakeEmulator(): Promise<{ server: grpc.Server; port: number }> {
  const root = fileURLToPath(new URL('../../proto', import.meta.url));
  const files = ['common', 'target', 'session', 'debug', 'media', 'devices', 'analysis'].map(f => `consoledbg/v1/${f}.proto`);
  const definition = protoLoader.loadSync(files, { includeDirs: [root], keepCase: true, longs: Number, enums: String, defaults: true, oneofs: true });
  const pkg = (grpc.loadPackageDefinition(definition) as any).consoledbg.v1;
  const server = new grpc.Server();
  server.addService(pkg.Target.service, {
    Hello: (_call: unknown, done: grpc.sendUnaryData<unknown>) => done(null, { protocol_version: '1.0', emulator_name: 'Fake', emulator_version: '1', services: ['consoledbg.v1.Target'] }),
    Describe: (_call: unknown, done: grpc.sendUnaryData<unknown>) => done(null, { system: { id: 'fake', name: 'Fake' }, cpus: [{ id: 'cpu', isa: 'z80' }] }),
    LoadGame: (_call: unknown, done: grpc.sendUnaryData<unknown>) => done({ code: grpc.status.UNIMPLEMENTED, details: 'no games here' }),
  });
  // Ps2Emulator's network capture, served beside CDP.
  const net = (grpc.loadPackageDefinition(protoLoader.loadSync(['ps2debug/v1/network.proto'], { includeDirs: [root], keepCase: true, longs: Number, enums: String, defaults: true, oneofs: true })) as any).ps2debug.v1;
  server.addService(net.Network.service, {
    Status: (_call: unknown, done: grpc.sendUnaryData<unknown>) => done(null, { attached: true, ip: '192.168.1.10', capturing: false }),
    TakeCaptured: (_call: unknown, done: grpc.sendUnaryData<unknown>) => done(null, { frames: [{ direction: 'NET_RX', timestamp_us: 5, data: Buffer.from([1, 2, 3]) }] }),
  });
  // Ps2Emulator's online servers.
  const online = (grpc.loadPackageDefinition(protoLoader.loadSync(['ps2debug/v1/online.proto'], { includeDirs: [root], keepCase: true, longs: Number, enums: String, defaults: true, oneofs: true })) as any).ps2debug.v1;
  server.addService(online.Online.service, {
    Status: (_call: unknown, done: grpc.sendUnaryData<unknown>) => done(null, {
      running: true, server_ip: '192.0.2.1', servers: [{ name: 'MLS', port: 10075, state: 'online', connections: 2 }],
      activity: { players_online: 2 },
    }),
    Log: (call: grpc.ServerWritableStream<{ backlog: boolean }, unknown>) => {
      call.write({ time_ms: 1, level: 'info', server: 'MAS', text: call.request.backlog ? 'from the start' : 'new' });
      call.end();
    },
  });
  server.addService(pkg.Trace.service, {
    Records: (call: grpc.ServerWritableStream<unknown, unknown>) => {
      for (let index = 0; index < 5; index++) { call.write({ index, cpu: 'iop', pc: 0x1000 + index }); }
      call.end();
    },
  });
  return new Promise((resolve, reject) => {
    server.bindAsync('127.0.0.1:0', grpc.ServerCredentials.createInsecure(), (error, port) => (error ? reject(error) : resolve({ server, port })));
  });
}

test('attaching says hello, calls go through, and errors keep their gRPC status', async () => {
  const { server, port } = await fakeEmulator();
  try {
    const status = await target.attach(`127.0.0.1:${port}`);
    assert.equal(status.state, 'connected');
    assert.equal((status.hello as { emulator_name: string }).emulator_name, 'Fake');
    const described = await target.call('Target', 'Describe', {}) as { system: { id: string }; cpus: Array<{ isa: string }> };
    assert.equal(described.system.id, 'fake');
    assert.equal(described.cpus[0].isa, 'z80');
    const records = await target.collect('Trace', 'Records', { id: '1' }) as Array<{ index: number; pc: number }>;
    assert.deepEqual(records.map(r => r.pc), [0x1000, 0x1001, 0x1002, 0x1003, 0x1004]);
    assert.equal((await target.collect('Trace', 'Records', { id: '1' }, 2)).length, 2, 'cut at the limit');
    const net = await target.call('Network', 'Status', {}) as { attached: boolean; ip: string };
    assert.deepEqual([net.attached, net.ip], [true, '192.168.1.10'], 'extension services go through too');
    const taken = await target.call('Network', 'TakeCaptured', { max: 10 }) as { frames: Array<{ direction: string; data: string }> };
    assert.deepEqual(taken.frames.map(f => [f.direction, f.data]), [['NET_RX', 'AQID']]);
    const online = await target.call('Online', 'Status', {}) as { running: boolean; servers: Array<{ name: string; connections: number }> };
    assert.deepEqual([online.running, online.servers[0].name, online.servers[0].connections], [true, 'MLS', 2]);
    const log = await target.collect('Online', 'Log', { backlog: true }) as Array<{ server: string; text: string }>;
    assert.deepEqual(log.map(l => [l.server, l.text]), [['MAS', 'from the start']]);
    const failed = await target.call('Target', 'LoadGame', { path: 'x' }).then(() => null, e => e);
    assert.equal(statusCode(failed), grpc.status.UNIMPLEMENTED);
    assert.match(describeError(failed), /UNIMPLEMENTED: no games here/);
    target.stop();
    assert.equal(target.status.state, 'idle');
    await assert.rejects(target.call('Target', 'Describe', {}), /No emulator is connected/);
  } finally {
    target.stop();
    server.forceShutdown();
  }
});

test('attaching to nothing is an error, not a hang', async () => {
  const status = await target.attach('127.0.0.1:1');
  assert.equal(status.state, 'error');
  assert.match(status.error ?? '', /Could not connect/);
  target.stop();
});

test('64-bit map keys come out as decimal', () => {
  // protobufjs keys map<uint64, string> entries by the number's 8 little-endian bytes as characters.
  const hash = (n: bigint) => Array.from({ length: 8 }, (_, i) => String.fromCharCode(Number((n >> BigInt(8 * i)) & 0xffn))).join('');
  const reply = { fields: [{ name: 'MOD', values: { 0: 'normal', [hash(1n)]: 'chain', [hash(0x30n)]: 'PSMZ32', [hash(1n << 40n)]: 'high' } }], data: 'AAEC' };
  assert.deepEqual(decimalMapKeys(reply), {
    fields: [{ name: 'MOD', values: { 0: 'normal', 1: 'chain', 48: 'PSMZ32', 1099511627776: 'high' } }], data: 'AAEC',
  });
  assert.deepEqual(decimalMapKeys({ 'ee-ram': 1, GS_CSR: [2] }), { 'ee-ram': 1, GS_CSR: [2] }, 'ordinary keys stay');
});
