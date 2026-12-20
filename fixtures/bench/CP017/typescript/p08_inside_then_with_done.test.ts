import { describe, expect, it } from '@jest/globals';
import { Queue } from '../src/queue';

describe('Queue.drain', () => {
  it('resolves with every job result once the queue is empty', (done) => {
    const queue = new Queue();
    queue.push(async () => 1);
    queue.push(async () => 2);

    queue.start().then(() => {
      expect(queue.drain()).resolves.toEqual([1, 2]);
      done();
    });
  });
});
