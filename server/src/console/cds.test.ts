import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cdsArgs, runCds } from './cds.ts';

test('the compiler is asked for JSON from standard input', () => {
  assert.deepEqual(cdsArgs({ mode: 'check' }), ['cds', 'check', '-', '--json']);
  assert.deepEqual(cdsArgs({ mode: 'compile', labels: 'C:\\w\\labels\\SCUS-97275' }),
    ['cds', 'compile', '-', '--json', '--labels', 'C:\\w\\labels\\SCUS-97275']);
});

test('a program that is not a CDS compiler is explained', async () => {
  await assert.rejects(runCds({ program: 'C:\\no\\such\\ps2.exe', mode: 'check', source: 'nop' }), /The CDS compiler failed/);
});

test('a dump is disassembled by the emulator\'s disasm command', async () => {
  const { disasmArgs, runDisasm } = await import('./disasm.ts');
  assert.deepEqual(disasmArgs({ path: 'C:\ram.bin', offset: 0x100000, length: 0x40, at: 0x100000 }),
    ['disasm', 'C:\ram.bin', '--offset', '0x100000', '--length', '0x40', '--at', '0x100000', '--json']);
  await assert.rejects(runDisasm({ program: 'x', path: 'y', offset: -1, length: 4, at: 0 }), /32-bit/);
});
