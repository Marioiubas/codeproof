const request = require('supertest');
const { createApp } = require('../src/app');
const { createMemoryStore } = require('../src/store/memory');

describe('GET /api/todos', () => {
  it('returns only the current user\'s todos, newest first', async () => {
    const store = createMemoryStore();
    await store.todos.insert({ id: 1, owner: 'ada', title: 'old', createdAt: 1 });
    await store.todos.insert({ id: 2, owner: 'ada', title: 'new', createdAt: 2 });
    await store.todos.insert({ id: 3, owner: 'bob', title: 'other', createdAt: 3 });
    const verifyToken = jest.fn().mockResolvedValue({ sub: 'ada' });

    const app = createApp({ store, verifyToken });
    const res = await request(app).get('/api/todos').set('Authorization', 'Bearer t');

    expect(res.status).toBe(200);
    expect(res.body.map((t) => t.title)).toEqual(['new', 'old']);
  });
});
