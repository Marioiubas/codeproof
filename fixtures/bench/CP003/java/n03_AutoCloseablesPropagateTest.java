package org.apache.commons.lang3;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.Closeable;
import java.io.IOException;

import org.junit.jupiter.api.Test;

class AutoCloseablesTest extends AbstractLangTest {

    private static class ThrowingCloseable implements Closeable {

        private final IOException exception;

        ThrowingCloseable(final IOException exception) {
            this.exception = exception;
        }

        @Override
        public void close() throws IOException {
            throw exception;
        }
    }

    @Test
    void testClose_propagatesException() {
        final IOException cause = new IOException("boom");
        final ThrowingCloseable tc = new ThrowingCloseable(cause);
        final Exception thrown = assertThrows(Exception.class, () -> AutoCloseables.close(tc));
        assertEquals(cause, thrown);
    }
}
