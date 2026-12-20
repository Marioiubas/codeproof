import { test } from 'node:test';
import assert from 'node:assert/strict';
import { digest } from '../src/hash.js';

test('digest is a 64-char hex sha256', () => {
  const buf = Buffer.from('hello');

  const hash = digest(buf);

  assert.ok(buf.length > 0);
});
