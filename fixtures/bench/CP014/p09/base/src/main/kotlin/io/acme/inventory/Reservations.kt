package io.acme.inventory

class Reservations(private val available: MutableMap<String, Int>) {
    fun reserve(sku: String, qty: Int): Boolean {
        val left = available[sku] ?: return false
        if (qty > left) return false
        available[sku] = left - qty
        return true
    }
}
