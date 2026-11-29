import { test } from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import type { WebSocket } from 'ws';
import { icoFromPng, openCommand, progId, registerCalls } from './associations.ts';
import { attachWorkbench, deliverOpen } from './openRequests.ts';

test('a workspace type is registered for the current user, opening through the launcher', () => {
  const command = openCommand('C:\\node\\node.exe', 'C:\\studio\\server\\src\\open.ts');
  assert.equal(command, '"C:\\node\\node.exe" "C:\\studio\\server\\src\\open.ts" "%1"');
  assert.equal(openCommand('n', 'o', 6000), '"n" "o" --port 6000 "%1"');
  const calls = registerCalls({ extension: '.cdps2', description: 'PlayStation 2 console workspace' }, command, 'C:\\icon.ico');
  assert.equal(progId('.cdps2'), 'CodeDesignerStudio.cdps2');
  assert.ok(calls.every(c => c[0] === 'add' && c[1].startsWith('HKCU\\Software\\Classes\\') && c.at(-1) === '/f'));
  assert.deepEqual(calls.find(c => c[1] === 'HKCU\\Software\\Classes\\.cdps2'), ['add', 'HKCU\\Software\\Classes\\.cdps2', '/ve', '/d', 'CodeDesignerStudio.cdps2', '/f']);
  assert.deepEqual(calls.find(c => c[1].endsWith('\\shell\\open\\command'))?.slice(-3), ['/d', command, '/f']);
  assert.deepEqual(calls.find(c => c[1].endsWith('\\DefaultIcon'))?.slice(-3), ['/d', 'C:\\icon.ico', '/f']);
});

test('the icon wraps the PNG in an .ico', async () => {
  const png = await readFile(fileURLToPath(new URL('../../../web/public/codedesigner-icon.png', import.meta.url)));
  const ico = icoFromPng(png);
  assert.deepEqual([ico.readUInt16LE(0), ico.readUInt16LE(2), ico.readUInt16LE(4)], [0, 1, 1]);
  assert.equal(ico.readUInt32LE(14), png.length);
  assert.equal(ico.readUInt32LE(18), 22);
  assert.deepEqual(ico.subarray(22), png);
});

class FakeSocket extends EventEmitter {
  readonly OPEN = 1;
  readyState = 1;
  sent: string[] = [];
  send(data: string): void { this.sent.push(data); }
}

test('an opened file goes to the workbench tab focused last', async () => {
  assert.equal(deliverOpen('C:\\x.cdps2'), false);
  const a = new FakeSocket();
  const b = new FakeSocket();
  attachWorkbench(a as unknown as WebSocket);
  await new Promise(r => setTimeout(r, 5));
  attachWorkbench(b as unknown as WebSocket);
  await new Promise(r => setTimeout(r, 5));
  a.emit('message', JSON.stringify({ type: 'focus' }));
  assert.equal(deliverOpen('C:\\games\\SOCOM II.cdps2'), true);
  assert.deepEqual(a.sent.map(s => JSON.parse(s)), [{ type: 'open', path: 'C:\\games\\SOCOM II.cdps2' }]);
  assert.deepEqual(b.sent, []);
  a.emit('close');
  b.emit('close');
  assert.equal(deliverOpen('C:\\x.cdps2'), false);
});
