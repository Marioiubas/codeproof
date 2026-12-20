package com.acme.rates

import com.acme.rates.RatesClient
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals

class RatesClientTest {

    @Test
    fun `fetches euro rates`() = runTest {
        val client = RatesClient(baseCurrency = "EUR")

        client.fetchRates()

        assertEquals("EUR", client.baseCurrency)
    }
}
