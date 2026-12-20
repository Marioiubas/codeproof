package com.acme.kyc;

import java.util.Set;

public final class SanctionsCheck {
    private final Set<String> blockedCountries;

    public SanctionsCheck(Set<String> blockedCountries) {
        this.blockedCountries = blockedCountries;
    }

    public boolean screen(String name, String country) {
        if (blockedCountries.contains(country)) {
            return false;
        }
        return name != null && !name.isBlank();
    }
}
