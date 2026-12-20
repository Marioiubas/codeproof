package com.acme.invoice;

import java.util.Locale;
import org.approvaltests.Approvals;
import org.junit.jupiter.api.Test;

class InvoicePdfApprovalTest {

    @Test
    void rendersInvoiceText() {
        Invoice invoice = Fixtures.invoiceWithThreeLines();
        String text = new InvoiceRenderer(Locale.GERMANY).renderPlainText(invoice);
        Approvals.verify(text);
    }
}
