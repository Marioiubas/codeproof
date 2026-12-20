package io.acme.loans

import kotlin.test.Test
import kotlin.test.assertEquals

class EligibilityTest {
    // @req(LOAN-01)
    @Test
    fun adultWithIncomeIsApproved() {
        assertEquals("approved", Eligibility.decide(age = 30, income = 52_000, defaults = 0))
    }

    // @req(LOAN-01)
    @Test
    fun minorIsRejected() {
        assertEquals("rejected", Eligibility.decide(age = 16, income = 52_000, defaults = 0))
    }
}
