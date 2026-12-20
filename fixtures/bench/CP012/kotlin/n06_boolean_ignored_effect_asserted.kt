package com.acme.cart

import com.acme.cart.Cart
import com.acme.cart.Catalog
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.math.BigDecimal

class CartTest {

    @Test
    fun `adding an item twice increments its quantity`() {
        val cart = Cart(Catalog.inMemory("SKU-1" to BigDecimal("2.50")))

        cart.addItem("SKU-1")
        cart.addItem("SKU-1")

        assertEquals(2, cart.quantityOf("SKU-1"))
        assertEquals(BigDecimal("5.00"), cart.total())
    }
}
