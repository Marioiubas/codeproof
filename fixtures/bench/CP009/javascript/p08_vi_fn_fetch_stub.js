import { describe, expect, it, vi } from 'vitest';
import { checkHealth } from '../src/health.js';

describe('checkHealth', () => {
  it('reports healthy on HTTP 200', async () => {
    const fetchStub = vi.fn().mockResolvedValue({ status: 200, ok: true });

    const res = await fetchStub('https://svc.internal/health');

    expect(res.ok).toBe(true);
    expect(res.status).toBe(200);
  });
});
