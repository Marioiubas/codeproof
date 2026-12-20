const assert = require('node:assert');
const { test } = require('node:test');
const { normalizeLocale } = require('../lib/locale');

test('normalizeLocale maps regional variants', () => {
  assert.strictEqual(normalizeLocale('en_GB'), 'en-GB');
  assert.strictEqual(normalizeLocale('pt-br'), 'pt-BR');
  assert.notStrictEqual('en-GB', 'en-US');
});
