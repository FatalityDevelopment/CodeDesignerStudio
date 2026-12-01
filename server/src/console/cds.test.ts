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
