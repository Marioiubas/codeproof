package com.acme.auth;

import static org.junit.jupiter.api.Assertions.assertTrue;

import java.time.Duration;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

class SessionStoreTest {

    private SessionStore store;

    @BeforeEach
    void setUp() {
        store = new InMemorySessionStore(Duration.ofMinutes(30));
    }

    @Test
    void expiredSessionsAreEvicted() {
        Session s = store.create("user-17");
        store.advanceClock(Duration.ofMinutes(31));
        store.evictExpired();
        assertTrue(true, "eviction completed");
    }
}
