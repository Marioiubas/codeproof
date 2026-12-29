package com.acme.auth;

import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.Mockito.mockStatic;

import java.time.Instant;
import org.junit.jupiter.api.Test;
import org.mockito.MockedStatic;

class TokenTest {

    @Test
    void aTokenIsExpiredOneSecondAfterItsExpiry() {
        try (MockedStatic<SystemClock> clock = mockStatic(SystemClock.class)) {
            clock.when(SystemClock::now).thenReturn(Instant.parse("2026-01-01T00:00:01Z"));

            Token token = new Token("u1", Instant.parse("2026-01-01T00:00:00Z"));

            assertTrue(token.isExpired());
        }
    }
}
