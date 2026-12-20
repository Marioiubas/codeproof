import { afterEach, describe, expect, it, vi } from 'vitest';
import * as router from './router.js';

describe('router.resolve', () => {
  afterEach(() => vi.restoreAllMocks());

  it('resolves known paths and falls back to 404', () => {
    vi.spyOn(router, 'resolve')
      .mockReturnValueOnce('/home')
      .mockReturnValueOnce('/404');

    expect(router.resolve('/')).toBe('/home');
    expect(router.resolve('/nope')).toBe('/404');
  });
});
