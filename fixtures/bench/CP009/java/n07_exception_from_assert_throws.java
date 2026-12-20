package com.acme.money;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import org.junit.jupiter.api.Test;

class MoneyTest {

    @Test
    void rejectsNegativeAmounts() {
        IllegalArgumentException ex =
                assertThrows(IllegalArgumentException.class, () -> new Money(-1, "EUR"));

        assertEquals("amount must not be negative: -1", ex.getMessage());
    }
}
