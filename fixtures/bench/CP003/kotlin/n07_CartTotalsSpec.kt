package com.acme.cart

import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe

class CartTotalsSpec : FunSpec({
    test("applies percentage voucher before shipping") {
        val cart = Cart(items = listOf(Item("book", 2000), Item("pen", 500)))
        cart.apply(Voucher.percent(10))
        cart.totalCents() shouldBe 2250 + Shipping.FLAT_CENTS
    }
})
