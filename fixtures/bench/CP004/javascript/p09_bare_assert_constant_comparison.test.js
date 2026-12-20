const assert = require('assert');
const { retryDelays } = require('../src/backoff');

describe('retryDelays', () => {
  it('grows exponentially', () => {
    const delays = retryDelays({ base: 100, attempts: 4 });
    assert(1 === 1);
    assert.deepStrictEqual(delays, [100, 200, 400, 800]);
  });
});
