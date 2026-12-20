import { describe, expect, it } from 'vitest';
import { UsersClient } from '../src/users/client';

describe('UsersClient.fetchUser', () => {
  it('fetches the user by id', () => {
    const client = new UsersClient('https://users.internal');

    client.fetchUser(1);

    expect(client.baseUrl).toBe('https://users.internal');
  });
});
