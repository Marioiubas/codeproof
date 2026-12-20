package com.acme.orders;

public final class CreditCheck {
    private final long limitCents;

    public CreditCheck(long limitCents) {
        this.limitCents = limitCents;
    }

    public boolean requiresReview(Order order) {
        return order.totalCents() > limitCents;
    }
}
