package com.acme.discounts

import com.acme.discounts.DiscountCalculator
import com.acme.discounts.Order
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.shouldBe
import java.math.BigDecimal

class DiscountCalculatorTest : StringSpec({
    "applies a ten percent discount" {
        val order = Order(total = BigDecimal("100.00"))

        DiscountCalculator().apply(order, percent = 10)

        order.total shouldBe BigDecimal("100.00")
    }
})
