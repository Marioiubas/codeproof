package com.example.geo;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotSame;

import org.junit.jupiter.api.Test;

class PointTest {

    @Test
    void equalPointsShareHashCode() {
        Point a = new Point(3, 4);
        Point b = new Point(3, 4);
        assertNotSame(a, b);
        assertEquals(a, b);
        assertEquals(a.hashCode(), b.hashCode());
    }
}
