package io.acme.inventory

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ReservationsTest {
    // @req(WH-02)
    @Test
    fun reservesUntilStockRunsOut() {
        val stock = mutableMapOf("A-1" to 3)
        val r = Reservations(stock)
        assertTrue(r.reserve("A-1", 2))
        assertFalse(r.reserve("A-1", 2))
        assertEquals(1, stock["A-1"])
    }
}
