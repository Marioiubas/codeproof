const request = require('supertest');
const { createApp } = require('../src/app');
const { InMemoryUsers } = require('../src/users/memory');

describe('GET /users/:id', () => {
  it('returns the stored user', async () => {
    const users = new InMemoryUsers();
    const ada = { id: 1, name: 'Ada' };
    users.insert(ada);
    const app = createApp({ users });

    const res = await request(app).get('/users/1');

    expect(res.status).toBe(200);
    expect(res.body).toEqual(ada);
  });
});
