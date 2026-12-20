package com.acme.bank

import com.acme.bank.Account
import com.acme.bank.InsufficientFundsException
import java.math.BigDecimal
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class AccountTest {

    @Test
    fun `withdrawing more than the balance fails and keeps the balance`() {
        val account = Account(balance = BigDecimal("100"))

        val error = assertFailsWith<InsufficientFundsException> {
            account.withdraw(BigDecimal("500"))
        }

        assertEquals(BigDecimal("400"), error.shortfall)
        assertEquals(BigDecimal("100"), account.balance)
    }
}
