const only = require('only');

const { serializeUser } = require('../lib/serialize');

describe('serializeUser', () => {
  it('exposes only whitelisted fields', () => {
    const user = { id: 7, name: 'Ada', email: 'ada@example.com', passwordHash: 'x' };
    expect(serializeUser(user)).toEqual(only(user, 'id name email'));
  });

  it('never leaks the password hash', () => {
    expect(serializeUser({ id: 1, passwordHash: 'x' })).not.toHaveProperty('passwordHash');
  });
});
