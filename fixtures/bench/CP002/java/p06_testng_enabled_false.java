package com.example.billing;

import static org.testng.Assert.assertEquals;

import java.math.BigDecimal;
import org.testng.annotations.Test;

public class InvoiceCalculatorTest {

    private final InvoiceCalculator calculator = new InvoiceCalculator();

    @Test
    public void addsLineTotals() {
        assertEquals(calculator.total(new BigDecimal("10.00"), new BigDecimal("2.50")),
                new BigDecimal("12.50"));
    }

    @Test(enabled = false, description = "rounding mode under review")
    public void roundsHalfEvenOnTax() {
        assertEquals(calculator.tax(new BigDecimal("0.125")), new BigDecimal("0.12"));
    }
}
