import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { TtlCache } from '../src/ttl-cache'

describe('TtlCache', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('forgets entries after their ttl', () => {
    const cache = new TtlCache<string, number>({ ttlMs: 1_000 })
    cache.set('answer', 42)
    expect(cache.get('answer')).toBeDefined()

    vi.advanceTimersByTime(1_001)
    expect(cache.get('answer')).toBeUndefined()
  })
})
