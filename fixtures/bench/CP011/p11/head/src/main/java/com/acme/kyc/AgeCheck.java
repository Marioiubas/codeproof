package com.acme.kyc;

import java.time.LocalDate;
import java.time.Period;

public final class AgeCheck {
    private AgeCheck() {}

    public static boolean isAdult(LocalDate birth, LocalDate today) {
        return Period.between(birth, today).getYears() >= 18;
    }
}
