import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isAllowedHost, isAllowedOrigin, isAllowedRequest } from './security.ts';

const allowed = { ports: [5181, 5180] };

test('loopback hosts on our ports are allowed', () => {
  for (const host of ['127.0.0.1:5181', 'localhost:5180', 'LOCALHOST:5181', '[::1]:5181']) {
    assert.equal(isAllowedHost(host, allowed), true, host);
  }
});

test('other hosts, other ports and missing hosts are refused', () => {
  for (const host of ['evil.example:5181', '127.0.0.1:8080', '127.0.0.1', '10.0.0.5:5181', '', undefined]) {
    assert.equal(isAllowedHost(host, allowed), false, String(host));
  }
});

test('only the workbench origin may open a socket', () => {
  assert.equal(isAllowedOrigin('http://localhost:5180', allowed), true);
  assert.equal(isAllowedOrigin('http://127.0.0.1:5181', allowed), true);
  assert.equal(isAllowedOrigin(undefined, allowed), true);
  for (const origin of ['https://evil.example', 'http://localhost:9999', 'null', 'file://', 'https://localhost:5180']) {
    assert.equal(isAllowedOrigin(origin, allowed), false, origin);
  }
});

test('a rebinding page is refused even with a loopback origin port', () => {
  assert.equal(isAllowedRequest({ host: 'evil.example:5181', origin: 'http://evil.example:5181' }, allowed), false);
  assert.equal(isAllowedRequest({ host: 'localhost:5180', origin: 'http://localhost:5180' }, allowed), true);
});
