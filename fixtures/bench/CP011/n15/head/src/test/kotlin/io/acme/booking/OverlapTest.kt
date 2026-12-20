package io.acme.booking

import java.time.LocalDate
import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class OverlapTest {
    private fun d(day: Int) = LocalDate.of(2026, 7, day)

    // @req(BOOK-02)
    @Test
    fun overlappingStaysInTheSameRoomConflict() {
        assertTrue(conflicts(Stay("101", d(1), d(4)), Stay("101", d(3), d(6))))
    }

    // @req(BOOK-02)
    @Test
    fun differentRoomsNeverConflict() {
        assertFalse(conflicts(Stay("101", d(1), d(4)), Stay("102", d(1), d(4))))
    }
}
