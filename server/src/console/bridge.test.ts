import assert from 'node:assert/strict';
import { test } from 'node:test';
import { compileReply, findAll, handle } from './bridge.ts';

test('a scan finds every match, offset by where the chunk starts', () => {
  const found: number[] = [];
  findAll(Buffer.from('xxSealObject\0..SealObject\0'), Buffer.from('SealObject\0'), 0x100000, found);
  assert.deepEqual(found, [0x100002, 0x10000f]);
  const limited: number[] = [];
  findAll(Buffer.from('aaaa'), Buffer.from('a'), 0, limited, 2);
  assert.deepEqual(limited, [0, 1]);
});

test('COMPILECDS answers as Code Designer\'s bridge did', () => {
  assert.deepEqual(compileReply({
    codes: [{ code: '20100000', value: '24020001', line: 2 }], errors: true,
    diagnostics: [{ severity: 'error', message: 'bad', line: 3, column: 1, code: 'CDS0002' }, { severity: 'warning', message: 'hm' }],
  }), {
    Success: false,
    Results: [{ Success: true, Hex: '20100000 24020001', Line: 2 }],
    Diagnostics: [
      { Severity: 2, Message: 'bad', Line: 3, Column: 1, Code: 'CDS0002' },
      { Severity: 1, Message: 'hm', Line: undefined, Column: undefined, Code: undefined },
    ],
  });
});

test('requests it cannot serve fail with a reason', async () => {
  await assert.rejects(handle({ Command: 'READMEM', Address: 0, Length: 4, Region: 'iop' }), /Only the EE/);
  await assert.rejects(handle({ Command: 'FROB' }), /Unknown command "FROB"/);
  await assert.rejects(handle({ Command: 'READMEM', Address: 0, Length: 4 }), /No emulator is connected/);
  await assert.rejects(handle({ Command: 'COMPILECDS', Data: '' }), /start the emulator/);
});
