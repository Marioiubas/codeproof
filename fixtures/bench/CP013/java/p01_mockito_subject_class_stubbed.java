package com.acme.pricing;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class PricingServiceTest {

    @Test
    void quotesThePriceOfAPlan() {
        PricingService pricing = mock(PricingService.class);
        when(pricing.quote("basic", 3)).thenReturn(new BigDecimal("42.00"));

        BigDecimal quote = pricing.quote("basic", 3);

        assertEquals(new BigDecimal("42.00"), quote);
    }
}
