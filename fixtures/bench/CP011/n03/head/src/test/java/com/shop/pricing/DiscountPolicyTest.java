package com.shop.pricing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class DiscountPolicyTest {
    private final DiscountPolicy policy = new DiscountPolicy();

    // @req(PRC-01)
    @ParameterizedTest
    @CsvSource({
        "150, false, 15",
        "150, true, 20",
        "30, true, 10",
        "5, false, 0",
    })
    void stacksVolumeAndMemberDiscounts(int quantity, boolean member, int expected) {
        assertEquals(expected, policy.percentFor(quantity, member));
    }
}
