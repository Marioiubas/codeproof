const { memoize } = require('../src/memoize');

describe('memoize', () => {
  it('computes once per distinct argument list', () => {
    const slowSquare = jest.fn((n) => n * n);
    const fast = memoize(slowSquare);

    expect(fast(3)).toBe(9);
    expect(fast(3)).toBe(9);
    expect(fast(4)).toBe(16);
    expect(slowSquare).toHaveBeenCalledTimes(2);
  });
});
