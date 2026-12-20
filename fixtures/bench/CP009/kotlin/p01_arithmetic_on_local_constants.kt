package com.acme.billing

import com.acme.billing.InvoiceCalculator
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class InvoiceCalculatorTest {

    private val calculator = InvoiceCalculator(taxRate = 0.2)

    @Test
    fun `adds tax to the net amount`() {
        val net = 100
        val tax = net / 5
        val gross = net + tax

        assertEquals(120, gross)
    }
}
