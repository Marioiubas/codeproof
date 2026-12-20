package com.example.stats

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class LinearRegressionTest {

    private fun fit(points: List<Pair<Double, Double>>): Line =
        LinearRegression.leastSquares(points)

    @Test
    fun `fit recovers slope and intercept of exact points`() {
        val line = fit(listOf(0.0 to 1.0, 1.0 to 3.0, 2.0 to 5.0))
        assertEquals(2.0, line.slope, 1e-9)
        assertEquals(1.0, line.intercept, 1e-9)
    }

    @Test
    fun `fit of a single point is horizontal`() {
        val line = fit(listOf(4.0 to 7.0))
        assertEquals(0.0, line.slope, 1e-9)
    }
}
