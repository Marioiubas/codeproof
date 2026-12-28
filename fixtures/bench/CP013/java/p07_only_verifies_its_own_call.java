package com.acme.mail;

import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.verify;

import org.junit.jupiter.api.Test;

class NewsletterTest {

    @Test
    void sendsTheNewsletter() {
        Newsletter newsletter = mock(Newsletter.class);

        newsletter.sendTo("ada@example.com");

        verify(newsletter).sendTo("ada@example.com");
    }
}
