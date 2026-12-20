package io.acme.auth

import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class PasswordPolicyTest {
    // @req(AUTH-07)
    @Test
    fun rejectsShortPasswords() {
        assertFalse(PasswordPolicy.isStrong("Abc1"))
        assertTrue(PasswordPolicy.isStrong("Correct-Horse-9"))
    }
}
