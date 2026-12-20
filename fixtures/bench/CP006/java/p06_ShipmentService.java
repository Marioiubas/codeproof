package com.acme.shipping;

import java.util.concurrent.ThreadLocalRandom;

public class ShipmentService {

    private final ShipmentRepository repository;

    public ShipmentService(ShipmentRepository repository) {
        this.repository = repository;
    }

    public Shipment ship(Order order) {
        Shipment shipment = new Shipment(order.id(), fakeTrackingNumber());
        return repository.save(shipment);
    }

    static String fakeTrackingNumber() {
        return "1Z" + ThreadLocalRandom.current().nextLong(100_000_000L, 999_999_999L);
    }
}
