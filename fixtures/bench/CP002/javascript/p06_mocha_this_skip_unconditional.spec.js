const assert = require('assert');
const { RateLimiter } = require('../src/rate-limiter');

describe('RateLimiter', function () {
  it('refills tokens after the window elapses', async function () {
    this.skip(); // TODO: depends on fake timers that leak between files

    const limiter = new RateLimiter({ tokens: 2, windowMs: 50 });
    assert.strictEqual(limiter.take(), true);
    assert.strictEqual(limiter.take(), true);
    assert.strictEqual(limiter.take(), false);
    await new Promise((r) => setTimeout(r, 60));
    assert.strictEqual(limiter.take(), true);
  });
});
