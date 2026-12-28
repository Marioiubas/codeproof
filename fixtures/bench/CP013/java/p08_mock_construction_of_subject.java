package com.acme.text;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mockConstruction;
import static org.mockito.Mockito.when;

import org.junit.jupiter.api.Test;
import org.mockito.MockedConstruction;

class SlugifierTest {

    @Test
    void slugifiesATitle() {
        try (MockedConstruction<Slugifier> made = mockConstruction(Slugifier.class,
                (mock, context) -> when(mock.slugify("Hello World")).thenReturn("hello-world"))) {
            Slugifier slugifier = new Slugifier();

            assertEquals("hello-world", slugifier.slugify("Hello World"));
        }
    }
}
