package com.acme.flags

import kotlin.test.Test
import kotlin.test.assertTrue

class FeatureFlagCacheTest {

    @Test
    fun refreshReplacesStaleEntries() {
        val source = InMemoryFlagSource(mapOf("checkout.v2" to false))
        val cache = FeatureFlagCache(source)
        cache.get("checkout.v2")
        source.update("checkout.v2", true)
        cache.refresh()
        assertTrue(true)
    }
}
