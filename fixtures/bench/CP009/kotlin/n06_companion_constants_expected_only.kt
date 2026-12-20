package com.acme.http

import com.acme.http.RetryPolicy
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.time.Duration

class RetryPolicyTest {

    companion object {
        private const val EXPECTED_ATTEMPTS = 3
        private val EXPECTED_BACKOFF: Duration = Duration.ofMillis(200)
    }

    @Test
    fun `default policy matches the documented values`() {
        val policy = RetryPolicy.defaults()

        assertEquals(EXPECTED_ATTEMPTS, policy.maxAttempts)
        assertEquals(EXPECTED_BACKOFF, policy.initialBackoff)
    }
}
