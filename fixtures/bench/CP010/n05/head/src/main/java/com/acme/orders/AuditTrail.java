package com.acme.orders;

import java.time.Instant;
import java.util.ArrayList;
import java.util.List;

public final class AuditTrail {
    private final List<String> entries = new ArrayList<>();

    public void record(String orderId, String decision) {
        entries.add(Instant.now() + " " + orderId + " " + decision);
    }

    public List<String> entries() {
        return List.copyOf(entries);
    }
}
