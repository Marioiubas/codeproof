package com.example.http;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class LimitsTest {

    @Test
    void defaultsMatchDocumentation() {
        assertEquals(8192, Limits.MAX_HEADER_BYTES);
        assertEquals(Limits.MAX_HEADER_BYTES * 4, new ServerConfig().maxRequestHeaderBytes());
    }
}
