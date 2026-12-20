import { RateLimiter } from './rate-limiter';

describe('RateLimiter', () => {
  let limiter: RateLimiter;

  beforeEach(() => {
    limiter = new RateLimiter({ max: 2, windowMs: 1000 });
  });

  it('allows two calls and blocks the third', () => {
    Promise.all([
      expect(limiter.acquire('a')).resolves.toBe(true),
      expect(limiter.acquire('a')).resolves.toBe(true),
      expect(limiter.acquire('a')).rejects.toThrow('rate limited'),
    ]);
  });
});
