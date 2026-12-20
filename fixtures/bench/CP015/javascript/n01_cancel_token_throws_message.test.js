import { describe, expect, it } from 'vitest';

import CancelToken from '../../lib/cancel/CancelToken.js';
import CanceledError from '../../lib/cancel/CanceledError.js';

describe('CancelToken (vitest browser)', () => {
  describe('throwIfRequested', () => {
    it('throws if cancellation has been requested', () => {
      let cancel;
      const token = new CancelToken((c) => {
        cancel = c;
      });

      cancel('Operation has been canceled.');

      expect(() => token.throwIfRequested()).toThrow(CanceledError);
      expect(() => token.throwIfRequested()).toThrow('Operation has been canceled.');
    });
  });
});
