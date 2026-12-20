package io.acme.auth

import kotlin.test.Test
import kotlin.test.assertEquals

class LockoutTest {
    // @req(AUTH-07)
    @Test
    fun fifthFailureLocksTheAccount() {
        val lockout = Lockout()
        val results = (1..5).map { lockout.recordFailure("ana") }
        assertEquals(listOf(false, false, false, false, true), results)
    }
}
