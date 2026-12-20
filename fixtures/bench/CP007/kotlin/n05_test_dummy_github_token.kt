package com.acme.bots

import kotlin.test.Test
import kotlin.test.assertEquals

class TokenRedactorTest {

    @Test
    fun keepsOnlyThePrefixAndLastFourCharacters() {
        val dummy = "ghp_TESTONLY000000000000000000000000abcd"
        assertEquals("ghp_********************************abcd", TokenRedactor.redact(dummy))
    }
}
