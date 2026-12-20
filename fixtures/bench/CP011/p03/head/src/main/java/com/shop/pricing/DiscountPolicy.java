package com.shop.pricing;

public final class DiscountPolicy {
    public int percentFor(int quantity, boolean member) {
        int pct = 0;
        if (quantity >= 100) {
            pct = 15;
        } else if (quantity >= 20) {
            pct = 5;
        }
        if (member && pct < 20) {
            pct += 5;
        }
        return pct;
    }
}
