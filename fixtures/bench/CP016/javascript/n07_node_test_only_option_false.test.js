const assert = require('node:assert/strict');
const { describe, it } = require('node:test');

const { compareVersions } = require('../lib/semver-lite');

// Flip `only` to true locally and run with --test-only to focus; committed as false.
const FOCUS = { only: false };

describe('compareVersions', () => {
  it('orders by major first', FOCUS, () => {
    assert.equal(compareVersions('2.0.0', '1.9.9'), 1);
  });

  it('treats a prerelease as lower', () => {
    assert.equal(compareVersions('1.0.0-rc.1', '1.0.0'), -1);
  });
});
