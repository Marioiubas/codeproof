package com.acme.sessions

import kotlin.test.Test
import kotlin.test.assertTrue
import java.time.Instant

class SessionExpiryTest {
    private class FixedClock(private var now: Instant) : Clock {
        override fun now(): Instant = now
        override fun tick() {}
        fun advanceSeconds(s: Long) { now = now.plusSeconds(s) }
    }

    @Test
    fun sessionExpiresAfterTtl() {
        val clock = FixedClock(Instant.parse("2024-01-01T00:00:00Z"))
        val store = SessionStore(clock, ttlSeconds = 60)
        val id = store.create("user-1")
        clock.advanceSeconds(61)
        assertTrue(store.isExpired(id))
    }
}
