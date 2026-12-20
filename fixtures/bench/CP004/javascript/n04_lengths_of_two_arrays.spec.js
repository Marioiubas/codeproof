const assert = require('assert');
const { splitEvenly } = require('../lib/split');

describe('splitEvenly', function () {
  it('produces halves of equal size', function () {
    const [left, right] = splitEvenly([1, 2, 3, 4, 5, 6]);
    assert.equal(left.length, right.length);
    assert.deepEqual(left.concat(right), [1, 2, 3, 4, 5, 6]);
  });
});
