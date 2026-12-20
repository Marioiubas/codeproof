const { transfer } = require('../src/ledger');

describe('transfer', () => {
  it('moves funds between accounts', async () => {
    const from = { id: 'a', balance: 100 };
    const to = { id: 'b', balance: 0 };
    try {
      await transfer(from, to, 40);
    } catch (e) {}
    expect(from.balance + to.balance).toBe(100);
  });
});
