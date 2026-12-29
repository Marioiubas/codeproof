package com.acme.checkout;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class CheckoutServiceTest {

    private final PaymentGateway gateway = mock(PaymentGateway.class);
    private final CheckoutService checkout = new CheckoutService(gateway);

    @Test
    void aDeclinedPaymentLeavesTheOrderUnpaid() {
        when(gateway.charge(any(), any())).thenReturn(PaymentResult.declined("insufficient funds"));

        Receipt receipt = checkout.pay("o-1", new BigDecimal("30.00"));

        assertEquals(ReceiptStatus.UNPAID, receipt.status());
        assertEquals(new BigDecimal("30.00"), receipt.outstanding());
    }
}
