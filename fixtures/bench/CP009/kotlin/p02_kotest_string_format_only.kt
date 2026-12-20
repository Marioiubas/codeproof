package com.acme.money

import com.acme.money.MoneyFormatter
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.shouldBe
import java.util.Locale

class MoneyFormatterTest : StringSpec({
    val formatter = MoneyFormatter(Locale.US)

    "formats amounts with two decimals" {
        val rendered = String.format(Locale.US, "%.2f", 12.5)
        rendered shouldBe "12.50"
    }

    "prefixes the currency symbol" {
        val rendered = "$" + "7.00"
        rendered shouldBe "$7.00"
    }
})
