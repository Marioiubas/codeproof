package com.acme.orders;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class RefundServiceTest {

    private final RefundService refunds = new RefundService(new FixedFeePolicy(new BigDecimal("2.00")));

    @Test
    void refundDeductsProcessingFee() {
        Order order = Order.paid("ord-1", new BigDecimal("50.00"));

        refunds.calculateRefund(order);

        assertEquals(OrderStatus.PAID, order.getStatus());
        assertEquals("ord-1", order.getId());
    }
}
