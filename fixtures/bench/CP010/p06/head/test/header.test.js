'use strict';

const assert = require('node:assert');
const { test } = require('node:test');
const { header } = require('../lib/header');

// @req(EXP-02)
test('header normalises column names', () => {
  assert.strictEqual(header([' Name ', 'EMAIL']), 'name,email');
  assert.strictEqual(header(['id']), 'id');
});
