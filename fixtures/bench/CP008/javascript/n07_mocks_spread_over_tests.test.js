const { RateLimiter } = require('../src/rate-limiter');

describe('RateLimiter', () => {
  it('allows up to the limit within one window', () => {
    const now = jest.fn().mockReturnValue(1_000);
    const limiter = new RateLimiter({ limit: 2, windowMs: 1_000, now });

    expect([limiter.take('k'), limiter.take('k'), limiter.take('k')]).toEqual([true, true, false]);
  });

  it('starts a new window once the old one has elapsed', () => {
    const now = jest.fn().mockReturnValueOnce(1_000).mockReturnValueOnce(1_000).mockReturnValue(2_001);
    const limiter = new RateLimiter({ limit: 1, windowMs: 1_000, now });

    expect([limiter.take('k'), limiter.take('k'), limiter.take('k')]).toEqual([true, false, true]);
  });

  it('reports remaining capacity per key', () => {
    const limiter = new RateLimiter({ limit: 3, windowMs: 1_000, now: () => 5_000 });
    limiter.take('a');

    expect(limiter.remaining('a')).toBe(2);
    expect(limiter.remaining('b')).toBe(3);
  });
});
