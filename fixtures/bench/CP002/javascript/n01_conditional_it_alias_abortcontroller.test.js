import { describe, it, vi } from 'vitest';
import assert from 'assert';
import composeSignals from '../../lib/helpers/composeSignals.js';

describe('helpers::composeSignals', () => {
  const runIfAbortController = typeof AbortController === 'function' ? it : it.skip;

  runIfAbortController('should abort when any of the signals abort', () => {
    let called;

    const controllerA = new AbortController();
    const controllerB = new AbortController();

    const signal = composeSignals([controllerA.signal, controllerB.signal]);

    signal.addEventListener('abort', () => {
      called = true;
    });

    controllerA.abort(new Error('test'));

    assert.ok(called);
  });

  runIfAbortController('should abort immediately when a signal is already aborted', () => {
    const controller = new AbortController();
    const reason = new Error('already aborted');

    controller.abort(reason);

    const signal = composeSignals([controller.signal]);

    try {
      assert.strictEqual(signal.aborted, true);
      assert.strictEqual(signal.reason.message, reason.message);
    } finally {
      signal.unsubscribe();
    }
  });
});
