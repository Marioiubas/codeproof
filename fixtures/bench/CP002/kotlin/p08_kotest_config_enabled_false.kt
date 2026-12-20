package com.example.inventory

import io.kotest.assertions.throwables.shouldThrow
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.shouldBe

class StockLedgerSpec : StringSpec({
    "reserving more than on hand fails" {
        val ledger = StockLedger(onHand = mapOf("sku-1" to 2))
        shouldThrow<InsufficientStock> { ledger.reserve("sku-1", 3) }
    }

    "releasing a reservation restores availability".config(enabled = false) {
        val ledger = StockLedger(onHand = mapOf("sku-1" to 5))
        val r = ledger.reserve("sku-1", 4)
        ledger.release(r)
        ledger.available("sku-1") shouldBe 5
    }
})
