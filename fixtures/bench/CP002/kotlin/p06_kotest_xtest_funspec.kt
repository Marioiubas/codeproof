package com.example.money

import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe

class MoneyFormatterSpec : FunSpec({
    val formatter = MoneyFormatter(locale = "en-US")

    test("formats whole dollars without cents") {
        formatter.format(Money.ofCents(1_200)) shouldBe "$12"
    }

    xtest("groups thousands with commas") {
        formatter.format(Money.ofCents(123_456_700)) shouldBe "$1,234,567"
    }
})
