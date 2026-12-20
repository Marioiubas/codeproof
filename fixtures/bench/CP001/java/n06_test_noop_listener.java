package com.acme.billing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class InvoiceServiceTest {
    private static final class IgnoringListener implements InvoiceListener {
        @Override
        public void onIssued(Invoice invoice) {}
    }

    @Test
    void totalsIncludeTax() {
        InvoiceService service = new InvoiceService(new IgnoringListener());
        Invoice invoice = service.issue(new BigDecimal("100.00"), new BigDecimal("0.20"));
        assertEquals(new BigDecimal("120.00"), invoice.total());
    }
}
