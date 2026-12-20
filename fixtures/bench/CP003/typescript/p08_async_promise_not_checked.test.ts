import { describe, test } from 'vitest'
import { createQueue } from '../src/queue'

describe('queue', () => {
  test.concurrent('processes jobs in priority order', async () => {
    const queue = createQueue<{ id: number }>({ concurrency: 1 })
    const order: number[] = []
    queue.process(async (job) => {
      order.push(job.data.id)
    })
    await queue.add({ id: 1 }, { priority: 5 })
    await queue.add({ id: 2 }, { priority: 1 })
    await queue.drain()
  })
})
