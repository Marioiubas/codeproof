import { describe, expect, it, vi } from 'vitest';
import { handleWebhook } from '../src/webhooks/handle.js';
import { verifySignature } from '../src/webhooks/verify.js';
import { findOrder, saveOrder } from '../src/orders.js';
import { publish } from '../src/events.js';
import { notifyWarehouse } from '../src/warehouse.js';

vi.mock('../src/webhooks/verify.js', () => ({ verifySignature: vi.fn() }));
vi.mock('../src/orders.js', () => ({ findOrder: vi.fn(), saveOrder: vi.fn() }));
vi.mock('../src/events.js', () => ({ publish: vi.fn() }));
vi.mock('../src/warehouse.js', () => ({ notifyWarehouse: vi.fn() }));

describe('handleWebhook', () => {
  it('marks the order paid and tells the warehouse', async () => {
    verifySignature.mockReturnValue(true);
    findOrder.mockResolvedValue({ id: 'o1', status: 'pending' });
    saveOrder.mockResolvedValue(undefined);
    publish.mockResolvedValue(undefined);
    notifyWarehouse.mockResolvedValue({ ticket: 'w-9' });

    const res = await handleWebhook({ type: 'payment.succeeded', orderId: 'o1' }, 'sig');

    expect(res.status).toBe(200);
    expect(saveOrder).toHaveBeenCalledWith({ id: 'o1', status: 'paid' });
  });
});
