package com.acme.retry;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import org.junit.jupiter.api.Test;

class RetryTest {

    @Test
    void retriesUntilTheThirdCallWorks() {
        Upstream upstream = mock(Upstream.class);
        when(upstream.fetch()).thenThrow(new IllegalStateException("down"))
            .thenThrow(new IllegalStateException("down"))
            .thenReturn("body");

        String body = Retry.upTo(3).call(upstream::fetch);

        assertEquals("body", body);
    }
}
