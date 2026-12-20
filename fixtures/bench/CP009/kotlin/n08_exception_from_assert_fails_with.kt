package com.acme.money

import com.acme.money.Money
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class MoneyTest {

    @Test
    fun `rejects negative amounts`() {
        val error = assertFailsWith<IllegalArgumentException> {
            Money.of(-1, "EUR")
        }

        assertEquals("amount must not be negative: -1", error.message)
    }
}
