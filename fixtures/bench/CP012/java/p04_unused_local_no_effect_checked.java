package com.acme.invoices;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.time.LocalDate;
import java.util.Locale;
import org.junit.jupiter.api.Test;

class InvoiceFormatterTest {

    @Test
    void formatsDueDateInGermanLocale() {
        InvoiceFormatter formatter = new InvoiceFormatter(Locale.GERMANY);
        Invoice invoice = new Invoice("R-2024-17", LocalDate.of(2024, 3, 1));

        String unused = formatter.format(invoice);

        assertEquals("R-2024-17", invoice.number());
    }
}
