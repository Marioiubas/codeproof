package com.acme.signup;

import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.verify;

import org.junit.jupiter.api.Test;

class RegistrationServiceTest {

    @Test
    void registeringSendsConfirmationMail() {
        Mailer mailer = mock(Mailer.class);
        RegistrationService service = new RegistrationService(mailer, new InMemoryUsers());

        service.register("lin@example.com");

        verify(mailer).send(eq("lin@example.com"), eq("Please confirm your address"));
    }
}
