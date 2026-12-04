import { test } from 'node:test';
import assert from 'node:assert/strict';
import { FRAME_HEADER, frameMessage } from './routes.ts';

test('a frame message says which screen it is, so a DS sends its two screens apart', () => {
  const data = Buffer.from([1, 2, 3, 4]);
  const message = frameMessage({ width: 1, height: 1, frame: 7, screen: 'bottom', data });
  assert.deepEqual([0, 4, 8, 12].map(at => message.readUInt32LE(at)), [1, 1, 7, 6]);
  assert.equal(message.subarray(FRAME_HEADER, FRAME_HEADER + 6).toString('utf8'), 'bottom');
  assert.deepEqual([...message.subarray(FRAME_HEADER + 6)], [1, 2, 3, 4]);
  // All screens composed: no id.
  assert.equal(frameMessage({ width: 1, height: 1, frame: 0, data }).readUInt32LE(12), 0);
});
