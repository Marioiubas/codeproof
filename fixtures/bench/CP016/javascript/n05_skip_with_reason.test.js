const { resolveDns } = require('../lib/resolve');

describe('resolveDns', () => {
  it('returns an IPv4 address for localhost', async () => {
    expect(await resolveDns('localhost', { family: 4 })).toBe('127.0.0.1');
  });

  // IPv6 loopback is disabled on the CI runners; see infra#88.
  it.skip('returns an IPv6 address for localhost', async () => {
    expect(await resolveDns('localhost', { family: 6 })).toBe('::1');
  });
});
