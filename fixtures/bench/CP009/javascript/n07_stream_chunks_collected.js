import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Readable } from 'node:stream';
import { splitLines } from '../src/split-lines.js';

test('splitLines yields one chunk per line across buffer boundaries', async () => {
  const input = Readable.from(['al', 'pha\nbe', 'ta\n']);
  const lines = [];

  for await (const line of input.pipe(splitLines())) {
    lines.push(line);
  }

  assert.deepEqual(lines, ['alpha', 'beta']);
});
