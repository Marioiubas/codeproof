import { describe, expect, it } from 'vitest';

import CancelToken from '../../lib/cancel/CancelToken.js';

describe('CancelToken (vitest browser)', () => {
  describe('throwIfRequested', () => {
    it('does not throw if cancellation has not been requested', () => {
      const token = new CancelToken(() => {});

      expect(() => token.throwIfRequested()).not.toThrow();
    });
  });
});
