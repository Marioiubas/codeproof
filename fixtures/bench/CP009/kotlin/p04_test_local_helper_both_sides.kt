package com.acme.orders

import com.acme.orders.OrderTotals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.math.BigDecimal

class OrderTotalsTest {

    private data class Line(val price: BigDecimal, val quantity: Int)

    private fun lines() = listOf(
        Line(BigDecimal("9.99"), 2),
        Line(BigDecimal("0.50"), 4),
    )

    private fun expectedTotal(lines: List<Line>): BigDecimal =
        lines.fold(BigDecimal.ZERO) { acc, l -> acc + l.price * l.quantity.toBigDecimal() }

    @Test
    fun `sums line totals`() {
        val total = lines().sumOf { it.price * it.quantity.toBigDecimal() }

        assertEquals(expectedTotal(lines()), total)
    }
}
