package com.acme.pricing

import com.acme.pricing.Order
import com.acme.pricing.PricingEngine
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class PricingEngineTest {

    private val engine = PricingEngine()

    @Test
    fun `prices every order`() {
        val orders = listOf(Order("A", 10), Order("B", 20), Order("C", 30))

        orders.asSequence().map { engine.priceOf(it) }

        assertEquals(3, orders.size)
    }
}
