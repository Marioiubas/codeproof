const { expect } = require('chai');
const { TtlCache } = require('../src/ttl-cache');

describe('TtlCache', function () {
  it('expires entries after their ttl', function () {
    let now = 1000;
    const cache = new TtlCache({ ttlMs: 500, now: () => now });

    cache.set('session', 'abc');
    expect(cache.get('session')).to.equal('abc');

    now = 1600;
    expect(cache.get('session')).to.equal(undefined);
  });
});
