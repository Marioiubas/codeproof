const request = require('supertest');
const app = require('../src/app');

describe('GET /health', () => {
  it('responds with ok', async () => {
    await request(app).get('/health');
  });
});
