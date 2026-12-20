package com.example.billing.invoice;

import static org.junit.jupiter.api.Assertions.assertDoesNotThrow;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.time.LocalDate;
import java.util.Optional;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

class InvoiceNumberParserTest {

    private final InvoiceNumberParser parser = new InvoiceNumberParser();

    @Test
    @DisplayName("parses a yearly-sequence invoice number")
    void parsesYearlySequence() {
        Optional<InvoiceNumber> parsed =
                assertDoesNotThrow(() -> parser.parse("INV-2024-000731", LocalDate.of(2024, 3, 1)));
        assertTrue(parsed.isPresent());
    }
}
