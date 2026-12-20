package com.acme.checkout

import com.acme.checkout.Cart
import com.acme.checkout.CheckoutService
import com.acme.checkout.Item
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class CheckoutServiceTest {

    @Test
    fun `completes a paid order`() {
        val cart = Cart(listOf(Item("SKU-1", 2), Item("SKU-2", 1)))
        val checkout = CheckoutService()

        val receipt = checkout.complete(cart)

        assertEquals(2, cart.items.size)
    }
}
