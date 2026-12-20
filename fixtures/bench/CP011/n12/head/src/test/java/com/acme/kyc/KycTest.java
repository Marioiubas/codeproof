package com.acme.kyc;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.time.LocalDate;
import java.util.Set;
import org.junit.jupiter.api.Test;

class KycTest {
    private static final LocalDate TODAY = LocalDate.of(2026, 1, 1);
    private final SanctionsCheck sanctions = new SanctionsCheck(Set.of("KP"));

    // @req(KYC-01)
    @Test
    void adultsPassAndMinorsFail() {
        assertTrue(AgeCheck.isAdult(LocalDate.of(1990, 5, 1), TODAY));
        assertFalse(AgeCheck.isAdult(LocalDate.of(2010, 5, 1), TODAY));
    }

    // @req(KYC-01)
    @Test
    void sanctionedCountriesAndBlankNamesAreRefused() {
        assertTrue(sanctions.screen("Ana Silva", "PT"));
        assertFalse(sanctions.screen("Kim", "KP"));
        assertFalse(sanctions.screen(" ", "PT"));
    }
}
