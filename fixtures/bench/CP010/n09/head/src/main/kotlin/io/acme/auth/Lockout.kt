package io.acme.auth

class Lockout(private val maxFailures: Int = 5) {
    private val failures = mutableMapOf<String, Int>()

    fun recordFailure(user: String): Boolean {
        val count = (failures[user] ?: 0) + 1
        failures[user] = count
        return count >= maxFailures
    }

    fun reset(user: String) {
        failures.remove(user)
    }
}
