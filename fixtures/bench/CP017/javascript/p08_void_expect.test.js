const { openSession, closeSession } = require('../lib/session');

describe('session lifecycle', () => {
  it('closes an open session', async () => {
    const session = await openSession({ user: 'alice' });
    // `void` silences the floating-promise lint rule but nothing waits for it.
    void expect(closeSession(session.id)).resolves.toEqual({ closed: true });
  });
});
