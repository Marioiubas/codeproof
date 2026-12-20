package com.acme.catalog.web;

import java.util.List;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.RequestParam;
import org.springframework.web.bind.annotation.RestController;

@RestController
public class ProductController {

    private static final List<Product> MOCK_PRODUCTS = List.of(
            new Product(1L, "Espresso cup", 9_50),
            new Product(2L, "Grinder", 129_00),
            new Product(3L, "Milk jug", 14_90));

    @GetMapping("/api/products")
    public List<Product> list(@RequestParam(defaultValue = "") String q) {
        return MOCK_PRODUCTS.stream()
                .filter(p -> p.name().toLowerCase().contains(q.toLowerCase()))
                .toList();
    }

    public record Product(long id, String name, int priceCents) {}
}
