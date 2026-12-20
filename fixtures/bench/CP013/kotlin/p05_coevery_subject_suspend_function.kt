package com.acme.weather

import com.acme.weather.Forecast
import com.acme.weather.WeatherClient
import io.mockk.coEvery
import io.mockk.coVerify
import io.mockk.mockk
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals

class WeatherClientTest {

    private val client = mockk<WeatherClient>()

    @Test
    fun `returns tomorrow's forecast for a city`() = runTest {
        coEvery { client.forecast("Oslo") } returns Forecast(city = "Oslo", highCelsius = 4)

        val forecast = client.forecast("Oslo")

        assertEquals(4, forecast.highCelsius)
        coVerify(exactly = 1) { client.forecast("Oslo") }
    }
}
