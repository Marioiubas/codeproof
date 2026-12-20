const { expect } = require('chai');

const { parseDuration } = require('../lib/duration');

describe('parseDuration', function () {
  it('rejects a unit it does not know', function () {
    let err;
    try {
      parseDuration('5 fortnights');
    } catch (e) {
      err = e;
    }
    expect(err).to.exist;
    expect(err).to.be.an.instanceof(RangeError);
  });
});
