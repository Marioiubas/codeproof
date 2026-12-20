import { describe, expect, it } from 'vitest';
import { fetchUser } from '../src/users/fetchUser';

describe('fetchUser', () => {
  it('rejects negative ids before calling the network', async () => {
    await expect(fetchUser(-1)).rejects.toThrow(RangeError);
  });
});
