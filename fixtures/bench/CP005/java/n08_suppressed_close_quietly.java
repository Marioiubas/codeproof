package com.example.io;

import java.io.Closeable;
import java.io.IOException;

public final class Streams {
    public static void closeQuietly(Closeable closeable) {
        if (closeable == null) {
            return;
        }
        try {
            closeable.close();
        // codeproof:ignore[swallowed_error] closeQuietly is the documented best-effort variant; callers use close() when they need the error
        } catch (IOException ignored) {
        }
    }
}
