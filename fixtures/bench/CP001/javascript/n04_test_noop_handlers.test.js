const { createQueue } = require('../src/queue');

describe('createQueue', () => {
  test('processes jobs in insertion order', async () => {
    const seen = [];
    const queue = createQueue({
      onDrain() {},
      onError: () => {},
      worker: async (job) => {
        seen.push(job.id);
      },
    });
    queue.push({ id: 1 });
    queue.push({ id: 2 });
    await queue.idle();
    expect(seen).toEqual([1, 2]);
  });
});
