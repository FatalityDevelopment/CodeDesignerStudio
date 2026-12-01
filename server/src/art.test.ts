import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fetchable } from './art.ts';

test('artwork is fetched only from https URLs on public hosts', () => {
  assert.equal(fetchable('https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/SCUS-97275.jpg')?.hostname, 'raw.githubusercontent.com');
  for (const bad of ['http://example.com/a.jpg', 'https://localhost/a.jpg', 'https://127.0.0.1/a.jpg', 'https://[::1]/a.jpg',
    'https://router/a.jpg', 'https://nas.local/a.jpg', 'https://user:pw@example.com/a.jpg', 'file:///C:/a.jpg', 'not a url']) {
    assert.equal(fetchable(bad), undefined, bad);
  }
});
