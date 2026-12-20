const db = require('../lib/db');
const { findActiveUsers } = require('../lib/userRepo');

jest.mock('../lib/db');

describe('findActiveUsers', () => {
  it('drops disabled users and sorts by name', async () => {
    db.query.mockResolvedValue([
      { id: 2, name: 'Zed', disabled: false },
      { id: 1, name: 'Amy', disabled: false },
      { id: 3, name: 'Bob', disabled: true },
    ]);

    const users = await findActiveUsers();

    expect(users.map((u) => u.id)).toEqual([1, 2]);
    expect(db.query).toHaveBeenCalledWith('SELECT * FROM users');
  });
});
