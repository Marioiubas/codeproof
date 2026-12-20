const { parseToken } = require('../src/auth');

async function expectInvalid(token, message) {
  await expect(parseToken(token)).rejects.toThrow(message);
}

describe('parseToken', () => {
  it('rejects malformed tokens', async () => {
    await expectInvalid('', 'empty token');
    await expectInvalid('a.b', 'expected three segments');
    await expectInvalid('a.b.c.d', 'expected three segments');
  });
});
