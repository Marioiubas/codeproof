const { expect } = require('chai');
const request = require('supertest');

const app = require('../../app');

describe('GET /api/health', function () {
  it('responds with a health payload', async function () {
    const res = await request(app).get('/api/health');

    expect(res).to.exist;
    expect(res.body).to.not.be.undefined;
    expect(res.body.uptime).to.exist;
  });
});
