'use strict'

const assert = require('node:assert')
const { once } = require('node:events')
const { JobQueue } = require('../lib/job-queue')

describe('JobQueue', function () {
  it('emits drained with the number of processed jobs', async function () {
    const queue = new JobQueue({ concurrency: 2 })
    queue.push(async () => 1)
    queue.push(async () => 2)
    queue.push(async () => 3)

    const [processed] = await once(queue, 'drained')

    assert.strictEqual(processed, 3)
  })
})
