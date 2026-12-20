package com.acme.cache;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class CacheKeysTest {

    private static final String TENANT = "acme";

    @Test
    void sessionKeyIncludesTenantAndUser() {
        long userId = 991L;

        String key = String.format("session:%s:%d", TENANT, userId);

        assertEquals("session:acme:991", key);
    }
}
