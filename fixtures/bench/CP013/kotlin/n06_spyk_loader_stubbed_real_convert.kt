package com.acme.fx

import com.acme.fx.CurrencyConverter
import io.mockk.every
import io.mockk.spyk
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.math.BigDecimal

class CurrencyConverterTest {

    @Test
    fun `converts through the loaded rate and rounds half-even`() {
        val converter = spyk(CurrencyConverter())
        every { converter.loadRates() } returns mapOf("EUR->USD" to BigDecimal("1.0825"))

        val usd = converter.convert(BigDecimal("10.00"), from = "EUR", to = "USD")

        assertEquals(BigDecimal("10.82"), usd)
    }
}
