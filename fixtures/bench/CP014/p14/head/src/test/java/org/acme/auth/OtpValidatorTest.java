package org.acme.auth;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

class OtpValidatorTest {
    private final OtpValidator validator = new OtpValidator();

    // @req(MFA-01)
    @Test
    void codesMustMatchExactly() {
        assertTrue(validator.matches("493021", "493021"));
        assertFalse(validator.matches("493021", "493012"));
        assertFalse(validator.matches(null, "493021"));
    }
}
