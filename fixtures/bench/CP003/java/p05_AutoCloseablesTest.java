package org.apache.commons.lang3;

import java.io.Closeable;
import java.io.IOException;
import java.util.Arrays;

import org.junit.jupiter.api.Test;

class AutoCloseablesTest extends AbstractLangTest {

    /** An AutoCloseable that always throws on close(). */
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
    void testCloseQuietly_iterable_swallowsExceptions() {
        final ThrowingCloseable tc1 = new ThrowingCloseable(new IOException("first"));
        final ThrowingCloseable tc2 = new ThrowingCloseable(new IOException("second"));
        AutoCloseables.closeQuietly(Arrays.asList(tc1, tc2));
    }
}
