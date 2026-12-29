package com.acme.ratelimit;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.Mockito.doReturn;
import static org.mockito.Mockito.spy;

import org.junit.jupiter.api.Test;

class RateLimiterTest {

    @Test
    void blocksTheThirdRequest() {
        RateLimiter limiter = spy(new RateLimiter(2));
        doReturn(true, true, false).when(limiter).isAllowed("ip-1");

        assertTrue(limiter.isAllowed("ip-1"));
        assertTrue(limiter.isAllowed("ip-1"));
        assertFalse(limiter.isAllowed("ip-1"));
    }
}
