import { expect, test } from 'vitest';
import { createApiClient } from '../src/http/client';

test('prefixes paths with the base URL and sends the token', async () => {
  let captured: Request | undefined;
  const client = createApiClient({
    baseUrl: 'https://api.example.test/v1',
    token: 't0k',
    fetch: async (req: Request) => {
      captured = req;
      return new Response('{}', { status: 200 });
    },
  });

  await client.get('/users/3');

  expect(captured?.url).toBe('https://api.example.test/v1/users/3');
  expect(captured?.headers.get('authorization')).toBe('Bearer t0k');
});
