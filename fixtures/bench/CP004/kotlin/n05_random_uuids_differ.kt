package com.example.ids

import kotlin.test.Test
import kotlin.test.assertNotEquals

class RequestIdTest {
    @Test
    fun eachRequestGetsAFreshId() {
        assertNotEquals(RequestId.next(), RequestId.next())
    }
}
