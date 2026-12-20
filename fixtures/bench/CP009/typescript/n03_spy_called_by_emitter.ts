import { describe, expect, it, vi } from 'vitest';
import { TypedEmitter } from '../src/events/typedEmitter';

describe('TypedEmitter', () => {
  it('passes the payload to every listener once', () => {
    const emitter = new TypedEmitter<{ saved: number }>();
    const listener = vi.fn();
    emitter.on('saved', listener);

    emitter.emit('saved', 5);

    expect(listener).toHaveBeenCalledTimes(1);
    expect(listener).toHaveBeenCalledWith(5);
  });
});
