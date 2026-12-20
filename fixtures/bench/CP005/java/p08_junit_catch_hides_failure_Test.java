package com.example.pricing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import java.util.ArrayList;
import java.util.List;
import org.junit.jupiter.api.Test;

class DiscountCalculatorTest {

    @Test
    void recordsAuditEntryWhenDiscountApplied() {
        List<String> audit = new ArrayList<>();
        DiscountCalculator calc = new DiscountCalculator(audit::add);
        try {
            calc.apply(new BigDecimal("100.00"), "GOLD");
        } catch (IllegalArgumentException e) {
        }
        assertEquals(List.of("GOLD:10%"), audit);
    }
}
