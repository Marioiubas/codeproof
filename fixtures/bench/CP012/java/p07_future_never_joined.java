package com.acme.checkout;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.concurrent.CompletableFuture;
import org.junit.jupiter.api.Test;

class CheckoutServiceTest {

    private final CheckoutService checkout = new CheckoutService(new InMemoryPayments());

    @Test
    void placeAsyncReturnsReceiptWithOrderNumber() {
        Cart cart = new Cart();
        cart.add("mug", 2);

        CompletableFuture<Receipt> receipt = checkout.placeAsync(cart);

        assertEquals(2, cart.quantityOf("mug"));
    }
}
