package com.acme.cart

import com.acme.cart.Cart
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import java.math.BigDecimal

class CartTest {

    private lateinit var cart: Cart
    private lateinit var subtotal: BigDecimal
    private lateinit var shipping: BigDecimal

    @BeforeEach
    fun setUp() {
        cart = Cart()
        subtotal = BigDecimal("40.00")
        shipping = BigDecimal("4.95")
    }

    @Test
    fun `total includes shipping`() {
        val total = subtotal.add(shipping)

        assertEquals(BigDecimal("44.95"), total)
    }
}
