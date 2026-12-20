package com.acme.http;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.time.Duration;
import org.junit.jupiter.api.Test;

class RetryPolicyTest {

    private static final int EXPECTED_ATTEMPTS = 3;
    private static final Duration EXPECTED_BACKOFF = Duration.ofMillis(200);

    @Test
    void defaultPolicyMatchesDocumentedValues() {
        RetryPolicy policy = RetryPolicy.defaults();

        assertEquals(EXPECTED_ATTEMPTS, policy.maxAttempts());
        assertEquals(EXPECTED_BACKOFF, policy.initialBackoff());
    }
}
