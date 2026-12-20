package com.example.cart

import io.kotest.core.spec.style.DescribeSpec
import io.kotest.matchers.shouldBe

class CartTotalsSpec : DescribeSpec({

    describe("subtotal") {
        it("sums line items") {
            Cart(listOf(Line("A", 2, 300), Line("B", 1, 150))).subtotal shouldBe 750
        }
    }

    fdescribe("discounts") {
        it("applies a percentage code") {
            val cart = Cart(listOf(Line("A", 1, 1000)))
            cart.apply(DiscountCode.percent("TEN", 10)).total shouldBe 900
        }
        it("never goes below zero") {
            val cart = Cart(listOf(Line("A", 1, 100)))
            cart.apply(DiscountCode.fixed("BIG", 500)).total shouldBe 0
        }
    }

    describe("tax") {
        it("adds VAT on the discounted total") {
            Cart(listOf(Line("A", 1, 1000)), vatPercent = 20).total shouldBe 1200
        }
    }
})
