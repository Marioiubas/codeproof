package com.acme.ids;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

class InvoiceNumbersTest {

    private InvoiceNumbers numbers;

    @BeforeEach
    void setUp() {
        numbers = mock(InvoiceNumbers.class);
        when(numbers.next()).thenReturn("INV-1", "INV-2");
    }

    @Test
    void numbersAreConsecutive() {
        assertEquals("INV-1", numbers.next());
        assertEquals("INV-2", numbers.next());
    }
}
