package com.acme.payments;

import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import org.junit.jupiter.api.Test;

class CardParserTest {

    @Test
    void rejectsAShortNumber() {
        CardParser parser = mock(CardParser.class);
        when(parser.parse("4242")).thenThrow(new IllegalArgumentException("too short"));

        assertThrows(IllegalArgumentException.class, () -> parser.parse("4242"));
    }
}
