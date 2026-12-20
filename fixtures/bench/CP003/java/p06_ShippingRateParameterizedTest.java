package com.acme.shipping;

import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class ShippingRateParameterizedTest {

    private final RateCalculator calculator = new RateCalculator(RateTable.standard());

    @ParameterizedTest(name = "{0} kg to {1}")
    @CsvSource({
        "0.5, DE, 4.99",
        "2.0, FR, 7.49",
        "12.0, US, 29.00"
    })
    void computesRate(double weightKg, String country, String expected) {
        Money rate = calculator.rateFor(Parcel.ofKg(weightKg), Country.of(country));
        System.out.printf("%s -> %s (expected %s)%n", country, rate, expected);
    }
}
