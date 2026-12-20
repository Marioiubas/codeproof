'use strict';

const assert = require('node:assert');
const { test } = require('node:test');
const { escapeCell } = require('../lib/escape');

// @req(EXP-02)
test('formula prefixes are neutralised', () => {
  assert.strictEqual(escapeCell('=SUM(A1:A9)'), "'=SUM(A1:A9)");
  assert.strictEqual(escapeCell('plain'), 'plain');
});
