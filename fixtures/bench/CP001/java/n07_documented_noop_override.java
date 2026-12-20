package com.acme.io;

import java.io.OutputStream;

/** An OutputStream that discards everything written to it, like /dev/null. */
public final class DiscardingOutputStream extends OutputStream {
    public static final DiscardingOutputStream INSTANCE = new DiscardingOutputStream();

    private DiscardingOutputStream() {}

    @Override
    public void write(int b) {
        // Intentionally discards the byte.
    }

    @Override
    public void write(byte[] b, int off, int len) {
        java.util.Objects.checkFromIndexSize(off, len, b.length);
    }
}
