package com.acme.fx;

import java.math.BigDecimal;
import java.math.RoundingMode;

public final class Converter {
    private final BigDecimal rate;

    public Converter(BigDecimal rate) {
        this.rate = rate;
    }

    public BigDecimal convert(BigDecimal amount, int minorDigits) {
        return amount.multiply(rate).setScale(minorDigits, RoundingMode.HALF_EVEN);
    }
}
