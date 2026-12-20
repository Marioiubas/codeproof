package io.acme.booking

import java.time.LocalDate

data class Stay(val room: String, val checkIn: LocalDate, val checkOut: LocalDate)

fun conflicts(a: Stay, b: Stay): Boolean {
    if (a.room != b.room) return false
    return a.checkIn < b.checkOut && b.checkIn < a.checkOut
}
