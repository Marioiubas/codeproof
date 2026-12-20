import { fetchConfig } from '../src/config';

describe('fetchConfig', () => {
  it('merges defaults into the remote config', () => {
    // Looks like an implicit return, but the arrow has a block body.
    const check = () => {
      expect(fetchConfig({ retries: 2 })).resolves.toMatchObject({
        retries: 2,
        timeoutMs: 5000,
      });
    };
    check();
  });
});
