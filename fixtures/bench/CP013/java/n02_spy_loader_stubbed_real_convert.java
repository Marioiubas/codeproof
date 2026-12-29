package com.acme.fx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.doReturn;
import static org.mockito.Mockito.spy;

import java.math.BigDecimal;
import java.util.Map;
import org.junit.jupiter.api.Test;

class CurrencyConverterTest {

    @Test
    void convertsThroughTheLoadedRate() {
        CurrencyConverter converter = spy(new CurrencyConverter());
        doReturn(Map.of("EUR->USD", new BigDecimal("1.0825"))).when(converter).loadRates();

        assertEquals(new BigDecimal("10.82"), converter.convert(new BigDecimal("10.00"), "EUR", "USD"));
    }
}
