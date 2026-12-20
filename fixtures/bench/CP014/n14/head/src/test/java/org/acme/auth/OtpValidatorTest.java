package org.acme.auth;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.time.Instant;
import org.junit.jupiter.api.Test;

class OtpValidatorTest {
    private final OtpValidator validator = new OtpValidator();
    private final Instant issued = Instant.parse("2026-01-01T10:00:00Z");

    // @req(MFA-01)
    @Test
    void codesMustMatchExactly() {
        assertTrue(validator.matches("493021", "493021"));
        assertFalse(validator.matches("493021", "493012"));
        assertFalse(validator.matches(null, "493021"));
    }

    // @req(MFA-01)
    @Test
    void codesExpireAfterFiveMinutesAndRejectFutureIssueTimes() {
        assertFalse(validator.isExpired(issued, issued.plusSeconds(300)));
        assertTrue(validator.isExpired(issued, issued.plusSeconds(301)));
        assertTrue(validator.isExpired(issued, issued.minusSeconds(1)));
    }
}
