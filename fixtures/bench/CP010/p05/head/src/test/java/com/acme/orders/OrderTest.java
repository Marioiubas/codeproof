package com.acme.orders;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class OrderTest {
    // @req(ORD-04)
    @Test
    void totalSumsAllLines() {
        Order order = new Order();
        order.addLine(1200);
        order.addLine(800);
        assertEquals(2000, order.totalCents());
    }
}
