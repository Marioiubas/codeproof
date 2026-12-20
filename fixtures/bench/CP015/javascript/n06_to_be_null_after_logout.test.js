import { beforeEach, describe, expect, it } from 'vitest';

import { createAuth } from '../src/auth.js';

describe('auth', () => {
  let auth;

  beforeEach(() => {
    auth = createAuth({ storage: new Map() });
  });

  it('clears the current user on logout', async () => {
    await auth.login('ada', 'pw');
    expect(auth.currentUser()).not.toBeNull();

    await auth.logout();
    expect(auth.currentUser()).toBeNull();
  });
});
