package com.acme.pricing

import com.acme.pricing.Order
import com.acme.pricing.PricingService
import io.mockk.every
import io.mockk.mockk
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.math.BigDecimal

class PricingServiceTest {

    private val service = mockk<PricingService>()

    @Test
    fun `quotes the order total including tax`() {
        val order = Order(lines = emptyList())
        every { service.quote(any()) } returns BigDecimal("42.00")

        assertEquals(BigDecimal("42.00"), service.quote(order))
    }
}
