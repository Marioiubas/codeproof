package com.acme.shipping;

import java.math.BigDecimal;

public class ShippingQuoteService {

    interface RateProvider {
        BigDecimal ratePerKg(String fromCountry, String toCountry);
    }

    private final RateProvider fakeRates = new RateProvider() {
        @Override
        public BigDecimal ratePerKg(String fromCountry, String toCountry) {
            return BigDecimal.ONE;
        }
    };

    public BigDecimal quote(String from, String to, BigDecimal weightKg) {
        return fakeRates.ratePerKg(from, to).multiply(weightKg);
    }
}
