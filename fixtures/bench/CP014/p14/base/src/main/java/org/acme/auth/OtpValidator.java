package org.acme.auth;

import java.time.Duration;
import java.time.Instant;

public final class OtpValidator {
    static final Duration VALIDITY = Duration.ofSeconds(300);

    public boolean matches(String expected, String given) {
        return expected != null && expected.equals(given);
    }

    public boolean isExpired(Instant issuedAt, Instant now) {
        return Duration.between(issuedAt, now).compareTo(VALIDITY) > 0;
    }
}
