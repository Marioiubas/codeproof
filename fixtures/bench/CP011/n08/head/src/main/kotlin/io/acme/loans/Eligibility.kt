package io.acme.loans

object Eligibility {
    fun decide(age: Int, income: Long, defaults: Int): String {
        if (age < 18) return "rejected"
        if (defaults > 2) return "rejected"
        return if (income >= 30_000) "approved" else "review"
    }
}
