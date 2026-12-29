package com.acme.cache;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.times;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import org.junit.jupiter.api.Test;

class CachingRatesTest {

    @Test
    void asksTheSourceOnce() {
        Rates source = mock(Rates.class);
        when(source.of("EUR")).thenReturn(108);
        Rates cached = new CachingRates(source);

        assertEquals(108, cached.of("EUR"));
        assertEquals(108, cached.of("EUR"));
        verify(source, times(1)).of("EUR");
    }
}
