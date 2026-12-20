package com.shop.pricing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class DiscountPolicyTest {
    private final DiscountPolicy policy = new DiscountPolicy();

    // @req(PRC-01)
    @Test
    void largeOrdersGetFifteenPercent() {
        assertEquals(15, policy.percentFor(150, false));
    }

    // @req(PRC-01)
    @Test
    void membersGetFivePercentOnTopOfVolume() {
        assertEquals(10, policy.percentFor(30, true));
    }
}
