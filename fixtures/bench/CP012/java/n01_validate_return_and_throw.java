package org.apache.commons.lang3;

import static org.apache.commons.lang3.LangAssertions.assertIllegalArgumentException;
import static org.apache.commons.lang3.LangAssertions.assertNullPointerException;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertSame;

import org.junit.jupiter.api.Nested;
import org.junit.jupiter.api.Test;

class ValidateTest extends AbstractLangTest {

    @Nested
    final class NotBlank {

        @Nested
        final class WithMessage {

            @Test
            void shouldReturnNonBlankValue() {
                assertSame("abc", Validate.notBlank("abc", "MSG"));
            }

            @Test
            void shouldThrowIllegalArgumentExceptionWithGivenMessageForBlankString() {
                final IllegalArgumentException ex = assertIllegalArgumentException(() -> Validate.notBlank("   ", "MSG"));
                assertEquals("MSG", ex.getMessage());
            }

            @Test
            void shouldThrowIllegalArgumentExceptionWithGivenMessageForEmptyString() {
                final IllegalArgumentException ex = assertIllegalArgumentException(() -> Validate.notBlank("", "MSG"));
                assertEquals("MSG", ex.getMessage());
            }

            @Test
            void shouldThrowIllegalArgumentExceptionWithGivenMessageForStringContainingOnlyWhitespaceChars() {
                final IllegalArgumentException ex = assertIllegalArgumentException(() -> Validate.notBlank(" \n \t \r \n ", "MSG"));
                assertEquals("MSG", ex.getMessage());
            }

            @Test
            void shouldThrowNullPointerExceptionWithGivenMessageForNullString() {
                final NullPointerException ex = assertNullPointerException(() -> Validate.notBlank(null, "MSG"));
                assertEquals("MSG", ex.getMessage());
            }
        }
    }
}
