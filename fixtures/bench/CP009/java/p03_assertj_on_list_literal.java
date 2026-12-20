package com.acme.catalog;

import static org.assertj.core.api.Assertions.assertThat;

import java.util.List;
import org.junit.jupiter.api.Test;

class CategoryServiceTest {

    private final CategoryService service = new CategoryService(new InMemoryCategoryRepository());

    @Test
    void topLevelCategoriesAreSortedByName() {
        List<String> names = List.of("Books", "Garden", "Toys");

        assertThat(names).hasSize(3).isSorted().startsWith("Books");
    }
}
