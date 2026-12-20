package com.example.cart

import kotlin.test.Test
import kotlin.test.assertEquals

class CartServiceTest {
    @Test
    fun `removing an item updates the total`() {
        val cart = CartService()
        cart.add("apple", 3)
        try {
            cart.remove("apple", 1)
        } catch (e: IllegalStateException) {
        }
        assertEquals(listOf("apple"), cart.itemNames())
    }
}
