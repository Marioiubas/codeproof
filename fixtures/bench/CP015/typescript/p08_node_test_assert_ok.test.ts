import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { createSessionStore } from '../src/session-store.js';

describe('session store', () => {
  it('creates a session for a known user', async () => {
    const store = createSessionStore({ ttlSeconds: 60 });
    const session = await store.create({ userId: 'u_42' });

    assert.ok(session);
    assert.ok(session.id);
    assert.notEqual(session.expiresAt, undefined);
  });
});
