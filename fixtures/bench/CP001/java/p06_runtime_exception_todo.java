package com.acme.inventory;

import java.util.List;
import java.util.Map;
import java.util.stream.Collectors;

public final class StockAllocator {
    private final Map<String, Integer> onHand;

    public StockAllocator(Map<String, Integer> onHand) {
        this.onHand = Map.copyOf(onHand);
    }

    public Map<String, Integer> allocate(List<OrderLine> lines) {
        throw new RuntimeException("TODO: allocate across warehouses");
    }

    public int available(String sku) {
        return onHand.getOrDefault(sku, 0);
    }

    public List<String> skus() {
        return onHand.keySet().stream().sorted().collect(Collectors.toList());
    }
}
