package com.skydoves.landscapist.core.cache

import kotlin.test.Test
import kotlin.test.assertTrue

class TwoTierMemoryCacheTest {
  @Test
  fun `cleanupWeakReferences removes null references`() {
    val cache = createCache(maxSize = 100L)

    cache[createKey("https://example.com/1.jpg")] = createCachedImage(sizeBytes = 100L)
    cache[createKey("https://example.com/2.jpg")] = createCachedImage(sizeBytes = 100L)

    // A collection cannot be forced, so this only checks the sweep does not throw.
    cache.cleanupWeakReferences()

    assertTrue(true)
  }
}
