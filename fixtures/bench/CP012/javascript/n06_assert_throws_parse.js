import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseQuery } from '../src/query.js';

test('parseQuery rejects unbalanced parentheses', () => {
  assert.throws(() => parseQuery('(a AND b'), {
    name: 'QuerySyntaxError',
    message: /unbalanced/,
  });
});
