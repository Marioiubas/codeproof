package org.example.tax;

import java.math.BigDecimal;

public final class VatRates {
    private static final BigDecimal STANDARD = new BigDecimal("0.20");
    private static final BigDecimal REDUCED = new BigDecimal("0.05");

    private VatRates() {}

    public static BigDecimal rateFor(String category) {
        if ("food".equals(category)) {
            return REDUCED;
        }
        return STANDARD;
    }
}
