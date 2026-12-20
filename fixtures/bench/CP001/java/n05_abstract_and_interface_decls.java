package com.acme.rates;

import java.math.BigDecimal;
import java.util.Currency;

public interface RateSource {
    BigDecimal rate(Currency from, Currency to);
}

abstract class CachingRateSource implements RateSource {
    private final java.util.Map<String, BigDecimal> cache = new java.util.concurrent.ConcurrentHashMap<>();

    protected abstract BigDecimal fetch(Currency from, Currency to);

    @Override
    public BigDecimal rate(Currency from, Currency to) {
        return cache.computeIfAbsent(from + ":" + to, k -> fetch(from, to));
    }
}
