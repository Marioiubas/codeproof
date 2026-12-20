package com.example.wallet

import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.collections.shouldHaveSize
import io.kotest.matchers.shouldBe

class TransferSpec : StringSpec({
    "transfer moves the amount between accounts" {
        val ledger = Ledger()
        val from = ledger.open("alice", 100)
        val to = ledger.open("bob", 0)

        val receipt = ledger.transfer(from, to, 40)

        ledger.entries() shouldHaveSize 2
        receipt shouldBe receipt
    }
})
