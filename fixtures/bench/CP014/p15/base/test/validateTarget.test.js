'use strict';

const assert = require('node:assert/strict');
const { test } = require('node:test');
const { validateTarget } = require('../src/validateTarget');

// @req(LINK-02)
test('javascript: and data: targets are refused', () => {
  assert.deepEqual(validateTarget('javascript:alert(1)'), { ok: false, reason: 'scheme' });
  assert.deepEqual(validateTarget('data:text/html,hi'), { ok: false, reason: 'scheme' });
});

// @req(LINK-02)
test('https targets are normalised', () => {
  assert.deepEqual(validateTarget('HTTPS://Example.com'), { ok: true, url: 'https://example.com/' });
});
