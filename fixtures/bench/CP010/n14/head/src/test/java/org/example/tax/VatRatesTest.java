package org.example.tax;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class VatRatesTest {
    // @req(TAX-02)
    @Test
    void foodUsesTheReducedRate() {
        assertEquals(new BigDecimal("0.05"), VatRates.rateFor("food"));
        assertEquals(new BigDecimal("0.20"), VatRates.rateFor("electronics"));
    }
}
