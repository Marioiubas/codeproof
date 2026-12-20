package com.example.cache;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

import java.time.Duration;
import org.junit.jupiter.api.Test;

class TtlCacheTest {

    private final ManualClock clock = new ManualClock();

    // Was @Disabled("flaky") until the cache took an injectable clock (#311).
    @Test
    void entryExpiresAfterTtl() {
        TtlCache<String, Integer> cache = new TtlCache<>(Duration.ofSeconds(5), clock);
        cache.put("k", 1);
        clock.advance(Duration.ofSeconds(4));
        assertEquals(1, cache.get("k"));
        clock.advance(Duration.ofSeconds(2));
        assertNull(cache.get("k"));
    }
}
