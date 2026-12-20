const { parseDuration } = require('../src/duration');

describe('parseDuration', () => {
  it('throws on unknown units', () => {
    expect(() => parseDuration('5 fortnights')).toThrow(/unknown unit "fortnights"/);
  });
});
