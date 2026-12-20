import { describe, expect, it } from 'vitest';
import { resolveHost } from '../src/dns';

describe('resolveHost', () => {
  it('resolves every configured host', async () => {
    const hosts = ['alpha.internal', 'beta.internal', 'gamma.internal'];
    const checks: Promise<void>[] = [];
    for (const host of hosts) {
      checks.push(expect(resolveHost(host)).resolves.toMatch(/^10\./));
    }
    await Promise.all(checks);
  });
});
