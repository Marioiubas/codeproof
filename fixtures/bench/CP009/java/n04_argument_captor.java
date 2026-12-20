package com.acme.signup;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.verify;

import org.junit.jupiter.api.Test;
import org.mockito.ArgumentCaptor;

class SignupServiceTest {

    @Test
    void sendsWelcomeMailToNewUser() {
        Mailer mailer = mock(Mailer.class);
        SignupService service = new SignupService(mailer);

        service.signUp("ada@example.com", "Ada");

        ArgumentCaptor<Mail> mail = ArgumentCaptor.forClass(Mail.class);
        verify(mailer).send(mail.capture());
        assertEquals("ada@example.com", mail.getValue().to());
        assertEquals("Welcome, Ada!", mail.getValue().subject());
    }
}
