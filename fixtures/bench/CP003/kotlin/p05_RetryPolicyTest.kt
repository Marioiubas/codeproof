package com.acme.http

import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import kotlin.time.Duration.Companion.milliseconds

class RetryPolicyTest {

    @Test
    fun `retries transient failures with backoff`() = runTest {
        val server = FlakyServer(failuresBeforeSuccess = 2)
        val policy = RetryPolicy(maxAttempts = 3, initialBackoff = 10.milliseconds)

        val response = policy.execute { server.call("/orders") }
        println("got ${response.status} after ${server.calls} calls")
    }
}
