package com.acme.fx;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class ConverterTest {
    // @req(FX-02)
    @Test
    void roundsHalfEvenToCents() {
        Converter c = new Converter(new BigDecimal("1.5"));
        assertEquals(new BigDecimal("1.88"), c.convert(new BigDecimal("1.25"), 2));
    }
}
