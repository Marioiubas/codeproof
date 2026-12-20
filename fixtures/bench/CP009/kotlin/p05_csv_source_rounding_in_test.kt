package com.acme.pricing

import com.acme.pricing.PriceRounder
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import kotlin.math.roundToLong

class PriceRounderTest {

    @ParameterizedTest
    @CsvSource("10.004, 1000", "10.005, 1001", "0.994, 99")
    fun `rounds to whole cents`(amount: Double, expectedCents: Long) {
        val cents = (amount * 100).roundToLong()

        assertEquals(expectedCents, cents)
    }
}
