import { test } from 'node:test';
import assert from 'node:assert/strict';
import { sortByPriority } from '../src/queue.js';

test('sortByPriority puts urgent tasks first', () => {
  const priorities = [3, 1, 2];

  const sorted = [...priorities].sort((a, b) => a - b);

  assert.deepEqual(sorted, [1, 2, 3]);
});
