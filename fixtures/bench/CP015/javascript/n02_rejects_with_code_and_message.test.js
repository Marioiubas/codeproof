import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import axios from '../../index.js';
import AxiosError from '../../lib/core/AxiosError.js';

const startRequest = (...args) => {
  const promise = axios(...args);
  const request = requests.at(-1);
  expect(request).toBeDefined();

  return { request, promise };
};

describe('requests (vitest browser)', () => {
  // https://bugzilla.mozilla.org/show_bug.cgi?id=1505389
  it('should reject when the response status is 0 (non-file protocol)', async () => {
    const { request, promise } = startRequest('/foo');

    request.respondWith({ status: 0 });

    const reason = await promise.catch((error) => error);

    expect(reason).toBeInstanceOf(AxiosError);
    expect(reason.code).toBe(AxiosError.ECONNABORTED);
    expect(reason.message).toBe('Request aborted');
  });
});
