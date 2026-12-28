package com.acme.billing;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.verify;

import org.junit.jupiter.api.Test;
import org.mockito.ArgumentCaptor;

class InvoiceJobTest {

    @Test
    void sendsOneReminderWithTheTotal() {
        Mailer mailer = mock(Mailer.class);

        new InvoiceJob(mailer).remind(new Invoice("i-1", 1250));

        ArgumentCaptor<Mail> mail = ArgumentCaptor.forClass(Mail.class);
        verify(mailer).send(mail.capture());
        assertEquals("Your invoice i-1: 12.50 EUR", mail.getValue().subject());
    }
}
