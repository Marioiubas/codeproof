'use strict';

const { sign, verify } = require('../lib/signature');

const NOW = 1700000000;
const body = '{"id":1}';
const header = (ts, secret = 'whsec') => `${ts},${sign(secret, ts, body)}`;

// @req(SIG-01)
test('a fresh, correctly signed payload verifies', () => {
  expect(verify('whsec', header(NOW - 10), body, NOW)).toBe(true);
});

// @req(SIG-01)
test('stale or forged payloads are rejected', () => {
  expect(verify('whsec', header(NOW - 301), body, NOW)).toBe(false);
  expect(verify('whsec', header(NOW, 'other'), body, NOW)).toBe(false);
  expect(verify('whsec', `${NOW},abcd`, body, NOW)).toBe(false);
});
