import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import axios from '../../index.js';

const startRequest = (...args) => {
  const promise = axios(...args);
  const request = requests.at(-1);
  expect(request).toBeDefined();

  return { request, promise };
};

describe('requests (vitest browser)', () => {
  it('should resolve when validateStatus returns true', async () => {
    const { request, promise } = startRequest('/foo', {
      validateStatus(status) {
        return status === 500;
      },
    });

    request.respondWith({ status: 500 });
    await expect(promise).resolves.toBeDefined();
  });

  it('should resolve when the response status is 0 (file protocol)', async () => {
    const { request, promise } = startRequest('file:///xxx');

    request.respondWith({
      status: 0,
      responseURL: 'file:///xxx',
    });

    await expect(promise).resolves.toBeDefined();
  });
});
