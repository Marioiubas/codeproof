import { describe, expect, test } from 'vitest'

import { createLimiter } from '../src/limiter'

describe.sequential('rate limiter', () => {
  test.concurrent('admits up to the burst size', async () => {
    const limiter = createLimiter({ burst: 3, perSecond: 1 })
    const results = await Promise.all([1, 2, 3, 4].map(() => limiter.tryAcquire()))
    expect(results).toEqual([true, true, true, false])
  })

  test('refills after a second', async () => {
    const limiter = createLimiter({ burst: 1, perSecond: 1, now: () => 0 })
    await limiter.tryAcquire()
    limiter.advance(1_000)
    expect(await limiter.tryAcquire()).toBe(true)
  })
})
