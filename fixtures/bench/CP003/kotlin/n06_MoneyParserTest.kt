package com.acme.money

import kotlin.test.Test
import kotlin.test.assertFailsWith

class MoneyParserTest {

    @Test
    fun rejectsAmountsWithThreeDecimals() {
        assertFailsWith<InvalidAmountException> {
            MoneyParser.parse("12.345 EUR")
        }
    }
}
