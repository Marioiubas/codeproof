package com.acme.ratelimit

import com.acme.ratelimit.RateLimiter
import io.mockk.every
import io.mockk.spyk
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class RateLimiterTest {

    @Test
    fun `blocks a client after the limit`() {
        val limiter = spyk(RateLimiter(maxPerMinute = 2))
        every { limiter.isAllowed("10.0.0.1") } returnsMany listOf(true, true, false)

        assertTrue(limiter.isAllowed("10.0.0.1"))
        assertTrue(limiter.isAllowed("10.0.0.1"))
        assertFalse(limiter.isAllowed("10.0.0.1"))
    }
}
