import { addAuthHeader } from '../src/http/auth';

describe('addAuthHeader', () => {
  it('sets a bearer authorization header', () => {
    const req = { url: '/me', headers: {} as Record<string, string> };

    addAuthHeader(req, 'abc123');

    expect(req.headers.authorization).toBe('Bearer abc123');
  });
});
