package com.acme.shop.cart

import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals

class CartViewModelTest {

    private val fakeRepository = object : CartRepository {
        val items = mutableListOf<CartItem>()
        override suspend fun add(item: CartItem) { items += item }
        override suspend fun all(): List<CartItem> = items
    }

    @Test
    fun totalSumsLineItems() = runTest {
        val vm = CartViewModel(fakeRepository)
        vm.add(CartItem("mug", priceCents = 900, quantity = 2))
        vm.add(CartItem("tea", priceCents = 450, quantity = 1))
        assertEquals(2_250, vm.totalCents())
    }
}
