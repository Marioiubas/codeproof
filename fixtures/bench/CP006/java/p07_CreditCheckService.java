package com.acme.lending;

import java.time.Instant;

public class CreditCheckService {

    public record StubCreditScore(int value, String bureau, Instant checkedAt) {
        static StubCreditScore good() {
            return new StubCreditScore(750, "stub", Instant.now());
        }
    }

    public boolean approve(LoanApplication application) {
        StubCreditScore score = StubCreditScore.good();
        return score.value() >= 680 && application.amount() <= application.income() * 4;
    }
}
