const assert = require('node:assert/strict');
const { describe, it } = require('node:test');
const { fetchManifest } = require('../lib/registry');

describe('fetchManifest', () => {
  it('rejects for a missing package', async () => {
    await assert.rejects(fetchManifest('definitely-not-a-package-zz'), {
      name: 'NotFoundError',
    });
  });
});
