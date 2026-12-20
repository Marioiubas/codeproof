import { describe, it, vi } from 'vitest';
import assert from 'assert';
import composeSignals from '../../lib/helpers/composeSignals.js';

describe('helpers::composeSignals', () => {

  describe('timeout and manual cancellation precedence', () => {
    it('keeps the first cancellation reason and clears the pending timeout', async () => {
      vi.useFakeTimers();
      const first = new AbortController();
      const second = new AbortController();
      const removeFirst = vi.spyOn(first.signal, 'removeEventListener');
      const removeSecond = vi.spyOn(second.signal, 'removeEventListener');

      try {
        const signal = composeSignals([first.signal, second.signal], 100);
        first.abort(new Error('manual cancellation'));
        const reason = signal.reason;

        assert.strictEqual(reason.code, 'ERR_CANCELED');
        assert.strictEqual(reason.message, 'manual cancellation');
        assert.strictEqual(vi.getTimerCount(), 0);
        assert.strictEqual(removeFirst.mock.calls.length, 1);
        assert.strictEqual(removeSecond.mock.calls.length, 1);

        second.abort(new Error('later cancellation'));
        await vi.advanceTimersByTimeAsync(200);
        assert.strictEqual(signal.reason, reason);
      } finally {
        vi.useRealTimers();
        vi.restoreAllMocks();
      }
    });

  });
});
