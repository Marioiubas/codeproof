/* eslint jest/no-focused-tests: "error" */
// Reminder: never commit `it.only` / `fdescribe` here; CI runs with --ci and
// the lint rule above, so focused tests fail the build.

import { formatBytes } from '../src/format-bytes';

describe('formatBytes', () => {
  it.each([
    [0, '0 B'],
    [1023, '1023 B'],
    [1024, '1 KiB'],
    [1536, '1.5 KiB'],
  ])('formats %d as %s', (input, expected) => {
    expect(formatBytes(input)).toBe(expected);
  });

  it('only accepts non-negative integers', () => {
    expect(() => formatBytes(-1)).toThrow(RangeError);
  });
});
