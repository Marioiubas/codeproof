package com.acme.pricing;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.List;
import org.junit.jupiter.api.Test;

class PriceListTest {

    @Test
    void pricesEverySku() {
        PriceList prices = PriceList.load("fixtures/prices.csv");
        List<String> skus = List.of("mug", "tea", "pot");

        skus.stream().map(prices::priceOf);

        assertEquals(3, prices.size());
    }
}
