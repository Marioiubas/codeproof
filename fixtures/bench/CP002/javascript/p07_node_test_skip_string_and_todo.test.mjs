import { test } from 'node:test';
import assert from 'node:assert/strict';

import { diffLines } from '../src/diff.mjs';

test('reports an inserted line', () => {
  assert.deepEqual(diffLines('a\nc', 'a\nb\nc'), [{ op: 'insert', line: 2, text: 'b' }]);
});

test('handles CRLF input', { skip: 'windows line endings not normalised yet' }, () => {
  assert.deepEqual(diffLines('a\r\nb', 'a\nb'), []);
});

test('detects moved blocks', { todo: true }, () => {
  assert.deepEqual(diffLines('a\nb\nc', 'c\na\nb'), [{ op: 'move', from: 3, to: 1 }]);
});
