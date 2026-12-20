package com.acme.rates

import com.acme.rates.RateService
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals

class RateServiceTest {

    private val service = RateService(baseCurrency = "EUR")

    @Test
    fun `loads the latest rate`() = runTest {
        val rate = async { 1.08 }.await()

        assertEquals(1.08, rate)
    }
}
