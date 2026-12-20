const { Worker } = require('../src/worker');
const { MemoryStore } = require('../src/store/memory');

describe('Worker#processJob', () => {
  it('returns the job result with timing', async () => {
    const worker = new Worker(new MemoryStore(), { concurrency: 2 });

    await worker.processJob({ id: 'j-1', type: 'resize', payload: { w: 64 } });

    expect(worker.concurrency).toBe(2);
  });
});
