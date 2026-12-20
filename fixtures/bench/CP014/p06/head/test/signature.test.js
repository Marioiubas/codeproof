'use strict';

const { sign, verify } = require('../lib/signature');

// @req(SIG-01)
test('signing is deterministic for the same timestamp and body', () => {
  const a = sign('whsec', 1700000000, '{"id":1}');
  expect(a).toHaveLength(64);
  expect(sign('whsec', 1700000000, '{"id":1}')).toBe(a);
});
