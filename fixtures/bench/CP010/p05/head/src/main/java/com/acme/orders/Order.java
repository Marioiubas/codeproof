package com.acme.orders;

import java.util.ArrayList;
import java.util.List;

public final class Order {
    private final List<Long> lines = new ArrayList<>();

    public void addLine(long cents) {
        lines.add(cents);
    }

    public long totalCents() {
        long sum = 0;
        for (long c : lines) {
            sum += c;
        }
        return sum;
    }
}
