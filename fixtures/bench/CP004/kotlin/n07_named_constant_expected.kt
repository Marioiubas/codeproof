package com.example.net

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class ClientConfigTest {
    @Test
    fun defaultsAreDocumented() {
        val config = ClientConfig.Builder().build()
        assertEquals(ClientConfig.DEFAULT_TIMEOUT_MS, config.timeoutMs)
        assertEquals(30_000L, ClientConfig.DEFAULT_TIMEOUT_MS)
    }
}
