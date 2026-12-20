package com.acme.orders;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

class CreditCheckTest {
    // @req(ORD-04)
    @Test
    void ordersAboveTheLimitNeedReview() {
        CreditCheck check = new CreditCheck(50_000);
        assertTrue(check.requiresReview(50_001));
        assertFalse(check.requiresReview(50_000));
    }
}
