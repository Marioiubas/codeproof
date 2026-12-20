package com.acme.events;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.Test;

class EventBusTest {

    @Test
    void deliversOnlyMatchingTopic() {
        EventBus bus = new EventBus();
        AtomicInteger received = new AtomicInteger();
        bus.subscribe("orders", event -> received.incrementAndGet());

        bus.publish("orders", "created");
        bus.publish("payments", "settled");
        bus.publish("orders", "shipped");

        assertEquals(2, received.get());
    }
}
