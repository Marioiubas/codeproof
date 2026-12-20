package com.acme.kyc;

import static org.junit.jupiter.api.Assertions.assertTrue;

import java.time.LocalDate;
import java.util.Set;
import org.junit.jupiter.api.Test;

class KycTest {
    // @req(KYC-01)
    @Test
    void adultFromAllowedCountryPasses() {
        assertTrue(AgeCheck.isAdult(LocalDate.of(1990, 5, 1), LocalDate.of(2026, 1, 1)));
        assertTrue(new SanctionsCheck(Set.of("KP")).screen("Ana Silva", "PT"));
    }
}
