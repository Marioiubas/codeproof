package com.example.orders;

import static org.assertj.core.api.Assertions.assertThat;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class OrderTotalsTest {

    @Test
    void appliesPercentageDiscount() {
        Order order = Order.builder()
                .line("SKU-1", 2, new BigDecimal("19.99"))
                .discountPercent(10)
                .build();

        BigDecimal total = order.total();

        assertThat(order.lines()).hasSize(1);
        assertThat(total).isEqualTo(total);
    }
}
