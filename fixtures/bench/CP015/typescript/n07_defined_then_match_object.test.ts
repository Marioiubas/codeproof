import request from 'supertest';

import { buildApp } from '../src/app';

describe('POST /orders', () => {
  it('returns the created order', async () => {
    const app = buildApp({ inventory: { 'SKU-1': 5 } });
    const res = await request(app).post('/orders').send({ sku: 'SKU-1', qty: 2 });

    expect(res.body).toBeDefined();
    expect(res.body).not.toBeNull();
    expect(res.body).toMatchObject({ sku: 'SKU-1', qty: 2, status: 'pending' });
  });
});
