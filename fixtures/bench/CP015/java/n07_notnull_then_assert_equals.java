package com.example.money;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class CurrencyConverterTest {

    @Test
    void convertsEuroToDollarAtFixedRate() {
        CurrencyConverter converter = new CurrencyConverter(RateTable.fixed("EUR", "USD", "1.10"));
        Money usd = converter.convert(Money.of("100.00", "EUR"), "USD");
        assertNotNull(usd);
        assertNotNull(usd.amount());
        assertEquals(new BigDecimal("110.00"), usd.amount());
    }
}
