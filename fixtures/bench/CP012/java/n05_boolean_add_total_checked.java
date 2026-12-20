package com.acme.cart;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.math.BigDecimal;
import org.junit.jupiter.api.Test;

class CartTest {

    @Test
    void addingSameSkuTwiceIncrementsQuantity() {
        Cart cart = new Cart(PriceBook.of("mug", new BigDecimal("12.50")));

        cart.addItem("mug");
        cart.addItem("mug");

        assertEquals(2, cart.quantityOf("mug"));
        assertEquals(new BigDecimal("25.00"), cart.total());
    }
}
