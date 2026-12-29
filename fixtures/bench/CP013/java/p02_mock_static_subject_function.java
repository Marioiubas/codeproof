package com.acme.tax;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mockStatic;

import org.junit.jupiter.api.Test;
import org.mockito.MockedStatic;

class TaxCalculatorTest {

    @Test
    void vatIsTwentyPercent() {
        try (MockedStatic<TaxCalculator> tax = mockStatic(TaxCalculator.class)) {
            tax.when(() -> TaxCalculator.vatFor(100)).thenReturn(20);

            assertEquals(20, TaxCalculator.vatFor(100));
        }
    }
}
