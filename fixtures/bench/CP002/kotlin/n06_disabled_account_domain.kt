package com.example.accounts

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class AccountTest {
    @Test
    fun disabledAccountCannotLogIn() {
        val account = Account(id = "a1", status = Status.ACTIVE)
        account.disable(reason = "chargeback")
        assertEquals(Status.DISABLED, account.status)
        assertFailsWith<AccountDisabledException> { account.login("pw") }
    }

    @Test
    fun skipVerificationFlagIsRejectedForAdmins() {
        assertFailsWith<IllegalArgumentException> {
            Account(id = "root", status = Status.ACTIVE, role = Role.ADMIN, skipVerification = true)
        }
    }
}
