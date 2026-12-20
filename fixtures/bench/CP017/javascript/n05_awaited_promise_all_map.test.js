const { fetchStatus } = require('../src/health');

describe('health endpoints', () => {
  it('reports 200 for every public endpoint', async () => {
    const urls = ['/healthz', '/readyz', '/livez'];
    await Promise.all(
      urls.map((url) => expect(fetchStatus(url)).resolves.toBe(200)),
    );
  });
});
