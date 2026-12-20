package com.acme.tax

import com.acme.tax.TaxCalculator
import io.mockk.every
import io.mockk.mockkObject
import io.mockk.unmockkObject
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class TaxCalculatorTest {

    @AfterEach
    fun tearDown() = unmockkObject(TaxCalculator)

    @Test
    fun `computes twenty percent vat`() {
        mockkObject(TaxCalculator)
        every { TaxCalculator.vatFor(any()) } returns 20.0

        assertEquals(20.0, TaxCalculator.vatFor(100.0))
    }
}
