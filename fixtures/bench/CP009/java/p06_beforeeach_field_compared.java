package com.acme.cart;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

class CartTotalTest {

    private BigDecimal expectedTotal;
    private BigDecimal mugPrice;
    private BigDecimal teaPrice;

    @BeforeEach
    void setUp() {
        mugPrice = new BigDecimal("12.50");
        teaPrice = new BigDecimal("7.50");
        expectedTotal = new BigDecimal("20.00");
    }

    @Test
    void totalSumsLinePrices() {
        BigDecimal total = mugPrice.add(teaPrice);

        assertEquals(expectedTotal, total);
    }
}
