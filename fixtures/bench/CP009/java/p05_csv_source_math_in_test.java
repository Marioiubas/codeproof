package com.acme.pricing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class RoundingTest {

    @ParameterizedTest
    @CsvSource({
        "10.004, 10.00",
        "10.005, 10.01",
        "-2.345, -2.35"
    })
    void roundsHalfAwayFromZero(double input, double expected) {
        double rounded = Math.signum(input) * Math.round(Math.abs(input) * 100) / 100.0;

        assertEquals(expected, rounded, 1e-9);
    }
}
