package com.acme.shop.payments;

import java.math.BigDecimal;
import java.util.UUID;
import org.springframework.stereotype.Service;

@Service
public class FakePaymentGateway implements PaymentGateway {

    @Override
    public PaymentResult charge(String customerId, BigDecimal amount) {
        if (amount.signum() <= 0) {
            throw new IllegalArgumentException("amount must be positive");
        }
        return PaymentResult.approved("fake-" + UUID.randomUUID());
    }
}
