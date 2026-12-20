package com.acme.billing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import java.util.List;
import org.junit.jupiter.api.Test;

class InvoiceCalculatorTest {

    record Line(String sku, BigDecimal net, BigDecimal tax) {}

    private static List<Line> sampleLines() {
        return List.of(
                new Line("A-1", new BigDecimal("100.00"), new BigDecimal("19.00")),
                new Line("B-2", new BigDecimal("50.00"), new BigDecimal("3.50")));
    }

    private static BigDecimal gross(List<Line> lines) {
        return lines.stream()
                .map(l -> l.net().add(l.tax()))
                .reduce(BigDecimal.ZERO, BigDecimal::add);
    }

    @Test
    void grossIsNetPlusTaxAcrossLines() {
        BigDecimal total = gross(sampleLines());

        assertEquals(new BigDecimal("172.50"), total);
    }
}
